//! A path preview describes the declarations. It cannot grant Docker access,
//! read application data, or return the contents of any file to the browser.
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
            });
        }
        let handle = tokio::runtime::Handle::try_current().map_err(|_| denied())?;
        let can_render = handle.block_on(compose::probe(cancel)).unwrap_or(false);
        let binds = handle.block_on(mounts.classify(cancel))?;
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
                self.preview_installed_mount(
                    &dir,
                    &selection.project_directory,
                    &path,
                    read_only,
                    role != "bind",
                )?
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
            if files.iter().any(|f| {
                f.present
                    && matches!(f.role.as_str(), "configs" | "secrets")
                    && !self.read_only_file(&selection.project_directory, &f.path)
            }) {
                return Err(unsupported("writable config or secret"));
            }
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
