//! Inspect TypeScript syntax without running the Script or loading its imports.
use crate::{ScriptContract, ScriptError, ScriptValueType as Type, public_field_name};
use std::{
    collections::BTreeMap,
    ops::ControlFlow,
    time::{Duration, Instant},
};
use tree_sitter::{Node, ParseOptions, Parser};

type Fields = BTreeMap<String, Type>;

/// Editor-only metadata. Never persisted with the public input/output contract.
#[derive(Default)]
pub struct ScriptAnalysis {
    pub references: Vec<ScriptReference>,
    pub inferred_inputs: Fields,
    pub issue: Option<String>,
    pub truncated: bool,
}

pub struct ScriptReference {
    pub name: String,
    pub output: bool,
    pub line: usize,
    /// One-based UTF-16 column, as used by Monaco.
    pub column: usize,
}

impl ScriptContract {
    pub fn preview(&mut self, code: &str) -> ScriptAnalysis {
        let mut analysis = ScriptAnalysis::default();
        if let Err(error) = self.inspect(code, Some(&mut analysis)) {
            // A syntax/complexity error stops traversal. A preview with only
            // the first few references must never replace a complete draft.
            analysis.truncated = true;
            analysis.issue = Some(error.to_string());
        }
        analysis
    }

    /// The caller supplies only inputs. Always replace the previous output map,
    /// including when the last run.setOutput call has been removed.
    pub fn detect_outputs(&mut self, code: &str) -> Result<(), ScriptError> {
        self.inspect(code, None)
    }

    fn inspect(
        &mut self,
        code: &str,
        analysis: Option<&mut ScriptAnalysis>,
    ) -> Result<(), ScriptError> {
        if code.len() > 256 * 1024 {
            return Err(ScriptError::Validation(
                "Limit Script code to 256 KiB.".into(),
            ));
        }
        self.outputs.clear();
        if !code.contains("setOutput") && (analysis.is_none() || !code.contains("args")) {
            return Ok(());
        }
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into())
            .expect("pinned TypeScript grammar");
        let start = Instant::now();
        let mut limit = |_: &tree_sitter::ParseState| {
            if start.elapsed() > Duration::from_millis(100) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let tree = parser
            .parse_with_options(
                &mut |offset, _| &code.as_bytes()[offset..],
                None,
                Some(ParseOptions::new().progress_callback(&mut limit)),
            )
            .ok_or_else(too_complex)?;
        let mut visitor = Detector {
            code,
            inputs: &self.inputs,
            hints: BTreeMap::new(),
            outputs: Fields::new(),
            scopes: vec![],
            analysis,
            last_position: (0, 0),
        };
        visitor.visit(tree.root_node(), 0)?;
        if let Some(analysis) = visitor.analysis
            && !analysis.truncated
        {
            analysis.inferred_inputs = visitor
                .hints
                .into_iter()
                .filter_map(|(name, ty)| Some((name.to_owned(), ty?)))
                .collect();
        }
        self.outputs = visitor.outputs;
        Ok(())
    }
}

fn too_complex() -> ScriptError {
    ScriptError::Validation("Simplify the Script to detect its outputs.".into())
}

fn invalid(node: Node, message: impl std::fmt::Display) -> ScriptError {
    ScriptError::Validation(format!(
        "Line {} · {message}",
        node.start_position().row + 1
    ))
}

struct Detector<'a, 'b> {
    analysis: Option<&'b mut ScriptAnalysis>,
    last_position: (usize, usize),
    code: &'a str,
    inputs: &'a Fields,
    // None records contradictory uses, even if a later use agrees with the first.
    hints: BTreeMap<&'a str, Option<Type>>,
    outputs: Fields,
    scopes: Vec<BTreeMap<&'a str, Option<Type>>>,
}

impl<'a> Detector<'a, '_> {
    fn reference(&mut self, node: Node, name: &str, output: bool) {
        let Some(analysis) = self.analysis.as_deref_mut() else {
            return;
        };
        if analysis.references.len() >= 512 {
            analysis.truncated = true;
            return;
        }
        let point = node.start_position();
        let start = node.start_byte();
        let line_start = start - point.column;
        // Count each prefix once even on a single long line.
        let (previous, column) = self.last_position;
        let (from, base) = if (line_start..=start).contains(&previous) {
            (previous, column)
        } else {
            (line_start, 0)
        };
        let column = base + self.code[from..start].encode_utf16().count();
        self.last_position = (start, column);
        analysis.references.push(ScriptReference {
            name: name.to_owned(),
            output,
            line: point.row + 1,
            column: column + 1 + usize::from(node.kind() != "property_identifier"),
        });
    }

    fn input<'tree>(&self, n: Node<'tree>) -> Option<(Node<'tree>, &'a str)> {
        if self.text(n.child_by_field_name("object")?) != "args" || self.lookup("args").is_some() {
            return None;
        }
        let key = n
            .child_by_field_name("property")
            .or_else(|| n.child_by_field_name("index"))?;
        let text = self.text(key);
        let name = match key.kind() {
            "property_identifier" => text,
            "string" | "template_string" if text.len() >= 2 && !key.has_error() => {
                &text[1..text.len() - 1]
            }
            _ => return None,
        };
        public_field_name(name).then_some((key, name))
    }

    fn text(&self, n: Node) -> &'a str {
        &self.code[n.byte_range()]
    }

    // Only direct evidence about the input itself. Conversions, logging and
    // truthiness tests say nothing about the original value's type.
    fn input_hint(&self, mut n: Node) -> Option<Type> {
        let mut parent = n.parent()?;
        while matches!(
            parent.kind(),
            "parenthesized_expression" | "non_null_expression"
        ) {
            n = parent;
            parent = n.parent()?;
        }
        let type_check = parent.kind() == "unary_expression"
            && self.text(parent.child_by_field_name("operator")?) == "typeof";
        if type_check {
            n = parent;
            parent = n.parent()?;
            if parent.kind() != "binary_expression" {
                return None;
            }
        }
        match parent.kind() {
            "variable_declarator" if parent.child_by_field_name("value") == Some(n) => {
                self.annotation(parent.child_by_field_name("type")?)
            }
            "as_expression" | "satisfies_expression" => self
                .annotation(parent.named_child(parent.named_child_count().checked_sub(1)? as u32)?),
            "binary_expression"
                if matches!(
                    self.text(parent.child_by_field_name("operator")?),
                    "===" | "!=="
                ) =>
            {
                let left = parent.child_by_field_name("left")?;
                let other = if left == n {
                    parent.child_by_field_name("right")?
                } else {
                    left
                };
                if type_check {
                    if !matches!(other.kind(), "string" | "template_string") {
                        return None;
                    }
                    return match self.text(other).trim_matches(['\'', '"', '`']) {
                        "number" => Some(Type::Number),
                        "boolean" => Some(Type::Boolean),
                        "string" => Some(Type::String),
                        _ => None,
                    };
                }
                match other.kind() {
                    "string" | "template_string" | "number" | "true" | "false" => {
                        self.infer(other, 0)
                    }
                    _ => None,
                }
            }
            "arguments" if parent.named_child_count() == 1 && self.lookup("Array").is_none() => {
                let call = parent.parent()?;
                // The only supported list type. The editor lets the author
                // override this suggestion or keep an untyped JSON payload.
                (self.text(call.child_by_field_name("function")?) == "Array.isArray")
                    .then_some(Type::Strings)
            }
            _ => None,
        }
    }

    fn visit(&mut self, n: Node, depth: usize) -> Result<(), ScriptError> {
        if depth > 96 {
            return Err(too_complex());
        }
        if n.is_error() || n.is_missing() {
            return Err(invalid(
                n,
                "Check the TypeScript syntax here before saving.",
            ));
        }
        let scope = matches!(
            n.kind(),
            "program"
                | "statement_block"
                | "arrow_function"
                | "function_declaration"
                | "function_expression"
                | "method_definition"
        );
        if scope {
            let mut bindings = BTreeMap::new();
            if n.kind() == "arrow_function"
                && let Some(parameter) = n.child_by_field_name("parameter")
            {
                bindings.insert(self.text(parameter), None);
            }
            // Function declarations shadow built-ins throughout their block,
            // including calls above the declaration.
            if matches!(n.kind(), "program" | "statement_block") {
                for child in n.named_children(&mut n.walk()) {
                    if matches!(
                        child.kind(),
                        "function_declaration" | "generator_function_declaration"
                    ) && let Some(name) = child.child_by_field_name("name")
                    {
                        bindings.insert(self.text(name), None);
                    }
                }
            }
            self.scopes.push(bindings);
        }
        match n.kind() {
            "variable_declarator" | "required_parameter" | "optional_parameter" => {
                if let Some(name) = n
                    .child_by_field_name("name")
                    .or_else(|| n.child_by_field_name("pattern"))
                    && name.kind() == "identifier"
                {
                    let ty = match n.child_by_field_name("type") {
                        Some(ty) => self.annotation(ty),
                        None => n
                            .child_by_field_name("value")
                            .and_then(|v| self.infer(v, 0)),
                    };
                    let key = self.text(name);
                    self.scopes
                        .last_mut()
                        .expect("program scope")
                        .insert(key, ty);
                }
            }
            "member_expression" | "subscript_expression" if self.analysis.is_some() => {
                if let Some((key, name)) = self.input(n) {
                    self.reference(key, name, false);
                    if self.analysis.as_ref().is_some_and(|a| !a.truncated)
                        && let Some(hint) = self.input_hint(n)
                    {
                        self.hints
                            .entry(name)
                            .and_modify(|previous| {
                                if *previous != Some(hint) {
                                    *previous = None;
                                }
                            })
                            .or_insert(Some(hint));
                    }
                }
            }
            "call_expression" => {
                if let Err(error) = self.call(n) {
                    // In the editor keep collecting references so the author can
                    // configure an input even when its output type is unknown.
                    let Some(analysis) = self.analysis.as_deref_mut() else {
                        return Err(error);
                    };
                    analysis.issue.get_or_insert_with(|| error.to_string());
                }
            }
            _ => {}
        }
        let mut cursor = n.walk();
        for child in n.children(&mut cursor) {
            if child.is_named() || child.is_missing() {
                self.visit(child, depth + 1)?;
            }
        }
        if scope {
            self.scopes.pop();
        }
        Ok(())
    }

    fn call(&mut self, call: Node) -> Result<(), ScriptError> {
        let Some(f) = call.child_by_field_name("function") else {
            return Ok(());
        };
        if !matches!(f.kind(), "member_expression" | "subscript_expression")
            || f.child_by_field_name("object").map(|o| self.text(o)) != Some("run")
            || self.lookup("run").is_some()
        {
            return Ok(());
        }
        if f.child_by_field_name("index")
            .is_some_and(|i| self.text(i).trim_matches(['\'', '"', '`']) == "setOutput")
        {
            return Err(invalid(f, "Use run.setOutput with a literal output name."));
        }
        if f.child_by_field_name("property").map(|p| self.text(p)) != Some("setOutput") {
            return Ok(());
        }
        let usage = || {
            invalid(
                call,
                "Use a fixed name and a value, e.g. run.setOutput(\"ready\", true).",
            )
        };
        let args = call.child_by_field_name("arguments").ok_or_else(usage)?;
        let mut cursor = args.walk();
        let mut values = args.named_children(&mut cursor).filter(|n| !n.is_extra());
        let key = values
            .next()
            .filter(|n| matches!(n.kind(), "string" | "template_string"))
            .ok_or_else(usage)?;
        let value = values.next().ok_or_else(usage)?;
        if values.next().is_some() || key.has_error() || self.text(key).len() < 2 {
            return Err(usage());
        }
        let name = &self.text(key)[1..self.text(key).len() - 1];
        if matches!(name, "kind" | "exitCode" | "scriptRunId") {
            return Err(invalid(
                key,
                format!("“{name}” is reserved for Script results. Choose another output name."),
            ));
        }
        if !public_field_name(name) {
            return Err(invalid(
                key,
                "Choose a public output name. Start with a letter and use up to 64 letters, digits or underscores.",
            ));
        }
        self.reference(key, name, true);
        if self.outputs.len() >= 16 && !self.outputs.contains_key(name) {
            return Err(invalid(key, "Use at most 16 Script outputs."));
        }
        let ty = self.infer(value, 0).ok_or_else(|| {
            if let Some((_, input)) = self.input(value) {
                return invalid(value, format!("Configure the “{input}” input so Citadel can determine the type of “{name}”."));
            }
            invalid(value, format!("Unknown type for “{name}”. Give the value an explicit type (string, number, boolean or string[])."))
        })?;
        if self
            .outputs
            .insert(name.to_owned(), ty)
            .is_some_and(|prev| prev != ty)
        {
            return Err(invalid(
                value,
                format!("Output “{name}” must have the same type in every branch."),
            ));
        }
        Ok(())
    }

    fn lookup(&self, key: &str) -> Option<&Option<Type>> {
        self.scopes.iter().rev().find_map(|s| s.get(key))
    }

    fn annotation(&self, node: Node) -> Option<Type> {
        let ty = self
            .text(node)
            .trim_start_matches(':')
            .split_whitespace()
            .collect::<String>();
        match ty.as_str() {
            "string" => Some(Type::String),
            "number" => Some(Type::Number),
            "boolean" => Some(Type::Boolean),
            "string[]" | "Array<string>" => Some(Type::Strings),
            _ => None,
        }
    }

    fn infer(&self, n: Node, depth: usize) -> Option<Type> {
        if depth > 32 {
            return None;
        }
        let infer = |v| self.infer(v, depth + 1);
        let field = |key| n.child_by_field_name(key);
        match n.kind() {
            "string" | "template_string" => Some(Type::String),
            "number" if !self.text(n).ends_with('n') => Some(Type::Number),
            "true" | "false" => Some(Type::Boolean),
            "identifier" => *self.lookup(self.text(n))?,
            "as_expression" => {
                self.annotation(n.named_child(n.named_child_count().checked_sub(1)? as u32)?)
            }
            "parenthesized_expression" | "non_null_expression" | "satisfies_expression" => {
                infer(n.named_child(0)?)
            }
            "member_expression" | "subscript_expression" => {
                self.inputs.get(self.input(n)?.1).copied()
            }
            // Only recognize direct, unshadowed conversions. Leave arbitrary
            // calls and library types to the editor and explicit annotations.
            "call_expression" => {
                let name = self.text(field("function")?);
                if self.lookup(name.split('.').next()?).is_some() {
                    return None;
                }
                match name {
                    "String" => Some(Type::String),
                    "Number" | "parseFloat" | "parseInt" => Some(Type::Number),
                    "Boolean" | "Array.isArray" => Some(Type::Boolean),
                    _ => None,
                }
            }
            "unary_expression" => match self.text(field("operator")?) {
                "!" => Some(Type::Boolean),
                "+" | "-" if infer(field("argument")?)? == Type::Number => Some(Type::Number),
                _ => None,
            },
            "binary_expression" => match self.text(field("operator")?) {
                "===" | "!==" | "==" | "!=" | "<" | ">" | "<=" | ">=" | "in" | "instanceof" => {
                    Some(Type::Boolean)
                }
                "+" | "-" | "/" | "*" | "%" | "**" | "??" | "||" | "&&" => {
                    let left = infer(field("left")?)?;
                    let right = infer(field("right")?)?;
                    let op = self.text(field("operator")?);
                    if op == "+" && [left, right].contains(&Type::String) {
                        Some(Type::String)
                    } else if matches!(op, "??" | "||" | "&&") {
                        (left == right).then_some(left)
                    } else {
                        (left == Type::Number && right == left).then_some(left)
                    }
                }
                _ => None,
            },
            "ternary_expression" => {
                let left = infer(field("consequence")?)?;
                (infer(field("alternative")?)? == left).then_some(left)
            }
            "array" => {
                let mut cursor = n.walk();
                n.named_children(&mut cursor)
                    .filter(|v| !v.is_extra())
                    .all(|v| infer(v) == Some(Type::String))
                    .then_some(Type::Strings)
            }
            _ => None,
        }
    }
}
