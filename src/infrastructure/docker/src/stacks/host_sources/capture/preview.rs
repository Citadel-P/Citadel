//! Bulk preview includes selected Compose documents and dependency metadata.
//! Open a single dependency only after verifying its role in the current project.
use super::*;
use crate::stacks::host_sources::{binds::local_path, compose};
use citadel_stacks::host::{FilePreview, HostDirectory, PreviewFile, ProjectFile, ProjectGrant};
use std::io::ErrorKind;

fn metadata(
    dir: &File,
    path: &str,
    allow_directory: bool,
) -> Result<Option<(bool, String)>, StackError> {
    let fd = match beneath(dir, path, OFlags::PATH) {
        Ok(fd) => fd,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(denied()),
    };
    let stat = fd.metadata().map_err(|_| denied())?;
    if stat.is_file() && stat.nlink() == 1 {
        Ok(Some((false, stamp(&stat))))
    } else if allow_directory && stat.is_dir() {
        Ok(Some((true, String::new())))
    } else {
        Err(denied())
    }
}

// Keep the order used by capture_graph, including absent optional inputs.
// Preview checks file metadata only for dependencies, never their contents.
pub(super) fn input_stamps(
    dir: &File,
    documents: &[Input],
    env: &[String],
    deps: &Dependencies,
) -> Result<Vec<String>, StackError> {
    let mut stamps: Vec<_> = documents.iter().map(|d| d.identity.clone()).collect();
    for path in env.iter().chain(deps.keys()) {
        stamps.push(
            metadata(dir, path, false)?
                .map(|(_, stamp)| stamp)
                .unwrap_or_default(),
        );
    }
    Ok(stamps)
}

impl Root {
    /// Rebuild the declaration graph from the selected YAML on the executor.
    /// Opening a tab reads only its own dependency, never other mounted data.
    pub(in crate::stacks::host_sources) fn read_dependency(
        &self,
        selection: &HostSpec,
        link: Option<&LinkIdentity>,
        input: &citadel_stacks::host::ProjectInput,
        cancel: &CancellationToken,
    ) -> Result<Option<Input>, StackError> {
        selection.validate()?;
        input.validate()?;
        let project = &selection.project_directory;
        if self.id != selection.root_id || !self.base_allowed(project, selection.base()) {
            return Err(denied());
        }
        self.check()?;
        let dir = self.project(project)?;
        let tree = identity(&dir)?;
        if let Some(link) = link {
            self.checked_mapping(project, &link.mapping)?;
            if tree != link.tree {
                return Err(StackError::ProjectIdentityChanged);
            }
        }
        check_base(&dir, selection).map_err(|_| denied())?;
        let private = link.map(|link| &link.private_inputs);
        let mut budget = 4 * MIB;
        let mut documents = Vec::new();
        let mut declarations = References::default();
        let mut mounts = Declarations::default();
        let mut count = 0;
        for path in &selection.compose_paths {
            if cancel.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            if !self.source_allowed(project, path) {
                return Err(denied());
            }
            let doc = read_checked(&dir, path, "compose", false, &mut budget, private)?
                .ok_or_else(denied)?;
            count += document(
                doc.contents.as_deref().ok_or_else(denied)?,
                selection.base(),
                &mut declarations,
                &mut mounts,
            )?;
            documents.push(doc);
        }
        let objects = std::mem::take(&mut declarations.objects);
        let deps = declarations.effective()?;
        let env = selection.project_env();
        self.validate_graph(selection, count, &env, &deps)?;
        let path = &input.path;
        let config = input.role == "configs";
        if config {
            if !objects.files()?.iter().any(|(role, raw)| {
                *role == "configs" && local_path(selection.base(), raw).as_ref().ok() == Some(path)
            }) {
                return Err(StackError::Forbidden);
            }
            if !self.preview_mount(&dir, project, path, true, true)? {
                return Err(StackError::ProjectIdentityChanged);
            }
        } else if input.role == "project" {
            // An unlinked request can supply its own --env-file. Only preview
            // conventional dotenv files until a custom selector is approved.
            let name = path.rsplit('/').next().unwrap_or_default();
            if !env.contains(path)
                || (link.is_none()
                    && name != ".env"
                    && !name.starts_with(".env.")
                    && !name.ends_with(".env")
                    && !deps.contains_key(path))
            {
                return Err(StackError::Forbidden);
            }
        } else if !deps
            .get(path)
            .is_some_and(|(role, _, _)| *role == input.role)
        {
            return Err(StackError::Forbidden);
        }
        let stamps = input_stamps(&dir, &documents, &env, &deps)?;
        if let Some(revision) = self.preview_revision {
            selection.verify_preview_revision(revision, stamps.iter().map(String::as_str))?;
        }
        if cancel.is_cancelled() {
            return Err(StackError::Cancelled);
        }
        if objects.secret_source(selection.base(), path)
            || (config && self.live_overlap(project, path, true))
        {
            return Ok(None);
        }
        let file = read_checked(&dir, path, &input.role, false, &mut (2 * MIB), None)?;
        if config && !self.preview_mount(&dir, project, path, true, true)? {
            return Err(denied());
        }
        for current in documents.iter().chain(file.iter()) {
            if metadata(&dir, &current.path, false)?
                .is_none_or(|(_, stamp)| stamp != current.identity)
            {
                return Err(StackError::ProjectIdentityChanged);
            }
        }
        self.check()?;
        if identity(&self.project(project)?)? != tree
            || stamps != input_stamps(&dir, &documents, &env, &deps)?
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(file)
    }

    pub(in crate::stacks::host_sources) fn preview_file(
        &mut self,
        mut request: PreviewFile,
        cancel: &CancellationToken,
    ) -> Result<FilePreview, StackError> {
        let selection = &mut request.selection;
        selection.root_id.clone_from(&self.id);
        selection.validate()?;
        if self.host_project(&selection.project_directory)
            != std::path::Path::new(&request.directory)
            || !self.base_allowed(&selection.project_directory, selection.base())
        {
            return Err(denied());
        }
        let dir = self.project(&selection.project_directory)?;
        check_base(&dir, selection).map_err(|_| denied())?;
        let mut budget = 4 * MIB;
        let mut files = Vec::new();
        let mut declarations = References::default();
        let mut mounts = Declarations::default();
        let mut documents = vec![];
        let mut count = 0;
        for path in &selection.compose_paths {
            if cancel.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            if !self.source_allowed(&selection.project_directory, path) {
                return Err(denied());
            }
            let input = read_input(&dir, path, "compose", true, &mut budget)?;
            files.push(ProjectFile {
                path: path.clone(),
                role: "compose".into(),
                optional: false,
                present: input.contents.is_some(),
                read_only: true,
                content: None,
            });
            if let Some(text) = input.contents.as_deref() {
                count += document(text, selection.base(), &mut declarations, &mut mounts)?;
                documents.push(input);
            }
        }
        let objects = std::mem::take(&mut declarations.objects);
        let services = std::mem::take(&mut declarations.services)
            .into_iter()
            .collect();
        let deps = declarations.effective()?;
        let env = selection.project_env();
        if documents.len() == selection.compose_paths.len() {
            self.validate_graph(selection, count, &env, &deps)?;
        } else {
            // An incomplete document set cannot safely determine file roles.
            return Ok(FilePreview {
                selection: request.selection,
                services,
                files,
                directory: None,
                can_render: false,
                needs_name: false,
            });
        }
        let stamps = input_stamps(&dir, &documents, &env, &deps)?;
        for ((path, role, optional), stamp) in env
            .into_iter()
            .map(|p| (p, "project", selection.env_mode == HostEnvMode::Default))
            .chain(deps.into_iter().map(|(p, (r, o, _))| (p, r, o)))
            .zip(stamps.iter().skip(documents.len()))
        {
            let present = !stamp.is_empty();
            files.push(ProjectFile {
                path,
                role: role.into(),
                optional,
                present,
                read_only: true,
                content: None,
            });
        }
        let handle = tokio::runtime::Handle::try_current().map_err(|_| denied())?;
        let can_render = handle.block_on(compose::probe(cancel)).unwrap_or(false);
        let binds = handle.block_on(mounts.classify(cancel))?;
        let mount_start = files.len();
        let mut grants = BTreeMap::<String, ProjectGrant>::new();
        for (role, raw, read_only) in objects
            .files()?
            .into_iter()
            .map(|(role, path)| (role, path, true))
            .chain(
                binds
                    .iter()
                    .map(|b| ("bind", b.source.as_str(), b.read_only)),
            )
        {
            if cancel.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            let path = if raw.starts_with('/') {
                if self.single_project {
                    return Err(unsupported(
                        "absolute data source without an installed grant",
                    ));
                }
                raw.to_owned()
            } else {
                local_path(selection.base(), raw)?
            };
            let present = if self.single_project {
                let info = metadata(&dir, &path, role == "bind")?;
                if let Some((directory, _)) = info.as_ref() {
                    grants
                        .entry(path.clone())
                        .and_modify(|g| g.read_only &= read_only)
                        .or_insert(ProjectGrant {
                            path: path.clone(),
                            directory: *directory,
                            read_only,
                        });
                }
                info.is_some()
            } else {
                true
            };
            if !files
                .iter()
                .any(|f| f.path == path && f.role == role && f.read_only == read_only)
            {
                files.push(ProjectFile {
                    path,
                    role: role.into(),
                    present,
                    optional: false,
                    read_only,
                    content: None,
                });
            }
        }
        let grants = grants.into_values().collect::<Vec<_>>();
        if self.single_project {
            self.reserve_project_data(&selection.project_directory,&grants).map_err(|_| {
                StackError::Validation("Choose distinct mount sources outside hidden or protected directories. Check for nested or overlapping paths.".into())
            })?;
            if !self.base_allowed(&selection.project_directory, selection.base())
                || files.iter().any(|f| {
                    matches!(
                        f.role.as_str(),
                        "compose" | "project" | "env_file" | "label_file"
                    ) && !self.source_allowed(&selection.project_directory, &f.path)
                })
            {
                return Err(unsupported("data and project input overlap"));
            }
        }
        // Private mounts have exact grants only after the overlap checks above.
        // Check the same parents and backing mount as the subsequent review.
        for file in files[mount_start..].iter_mut().filter(|file| file.present) {
            if cancel.is_cancelled() {
                return Err(StackError::Cancelled);
            }
            file.present = self.preview_mount(
                &dir,
                &selection.project_directory,
                &file.path,
                file.read_only,
                file.role != "bind",
            )?;
        }
        self.check()?;
        let tree = identity(&dir)?;
        if tree != identity(&self.project(&selection.project_directory)?)? {
            return Err(StackError::ProjectIdentityChanged);
        }
        let needs_name = !request.infer_name(
            documents
                .iter()
                .filter_map(|input| input.contents.as_deref()),
        );
        let revision = request
            .selection
            .preview_revision(stamps.iter().map(String::as_str))?;
        if request.include_compose {
            // The first entries are the selected documents, in CLI order.
            // Never reopen a path after checking role and mount separation.
            for (file, mut input) in files.iter_mut().zip(documents) {
                file.content = input.contents.take();
            }
        }
        let directory = self.single_project.then(|| HostDirectory {
            preview_revision: Some(revision),
            approval: request.approval,
            id: self.id.clone(),
            path: request.directory,
            identity: Some(tree),
            project: grants,
        });
        Ok(FilePreview {
            selection: request.selection,
            services,
            files,
            directory,
            can_render,
            needs_name,
        })
    }
}
