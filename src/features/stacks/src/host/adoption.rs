use super::{Capture, HostProject};
use crate::{
    ComposeProjectImportValidation, ComposeProjectServiceComparison, StackAdoptionIssue, StackError,
};
use std::collections::BTreeSet;

impl Capture {
    /// A valid model is necessary but never sufficient. Only reviewed regular
    /// IDs can become members. A duplicate slot blocks the entire batch.
    pub fn import_candidates(&self) -> Result<&HostProject, StackError> {
        let project = self
            .project
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        let model = self.model.as_ref().ok_or_else(|| {
            StackError::Conflict("Import requires a verified Compose installation.".into())
        })?;
        if !project.storage_breaks.is_empty()
            || self.selection.project_name() != project.name
            || model.services.is_empty()
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        let mut slots = BTreeSet::new();
        for (id, m) in &project.instances {
            if id.len() != 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            {
                return Err(StackError::ProjectIdentityChanged);
            }
            if m.one_off {
                continue;
            }
            if !model.services.contains_key(&m.service)
                || m.replica <= 0
                || !slots.insert((&m.service, m.replica))
            {
                return Err(StackError::Conflict(
                    "Resolve missing services or overlapping Compose replicas before importing."
                        .into(),
                ));
            }
        }
        if slots.is_empty() {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(project)
    }
    pub fn import_comparison(
        &self,
        automatic: bool,
    ) -> Result<ComposeProjectImportValidation, StackError> {
        let project = self.import_candidates()?;
        let model = self
            .model
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        let mut issues = Vec::new();
        let mut note = |code: &str, message: String| {
            issues.push(StackAdoptionIssue {
                code: code.into(),
                message,
                severity: "Warning".into(),
                field_path: None,
            })
        };
        note(
            if automatic {
                "HostAutomatic"
            } else {
                "HostStrict"
            },
            format!(
                "Project {} will remain on the host. Stack Read exposes approved services. Stack Logs and Terminal permissions allow those users to read logs or open a shell. Review inherited permissions before confirming. Literal YAML and env files will be retained encrypted. A future rollback may restore old passwords. {}. Deployments stay off.",
                project.name,
                if automatic {
                    "Automatic allows matching replacements to inherit Stack access without another review. Trust everyone who can write to Docker or the project"
                } else {
                    "Replacement IDs require review"
                }
            ),
        );
        let mut services = Vec::new();
        for (name, definition) in &model.services {
            let mut observed = Vec::new();
            for (id, m) in project
                .instances
                .iter()
                .filter(|(_, m)| &m.service == name && !m.one_off)
            {
                observed.push(m);
                note(
                    "HostMember",
                    format!(
                        "{} #{} · {} · {} · started {} · {}",
                        name, m.replica, id, m.state, m.started_at, m.image
                    ),
                );
                if m.config_hash != definition.config_hash || m.image != definition.image {
                    note(
                        "HostDifference",
                        format!(
                            "{} #{} differs from the selected Compose configuration.",
                            name, m.replica
                        ),
                    );
                }
            }
            services.push(ComposeProjectServiceComparison {
                name: name.clone(),
                runtime_container_count: observed.len(),
                runtime_image: observed.first().map(|m| m.image.clone()),
                defined_in_source: true,
                source_image: Some(definition.image.clone()),
            });
        }
        if project.instances.values().any(|m| m.one_off) {
            note(
                "HostExcluded",
                "One-off containers will remain unmanaged.".into(),
            );
        }
        Ok(ComposeProjectImportValidation {
            services,
            issues,
            preview_fingerprint: String::new(),
            importable_sensitive_environment_names: vec![],
            can_import_sensitive_environment_values: false,
        })
    }
}
