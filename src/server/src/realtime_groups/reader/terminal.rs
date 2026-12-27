use super::*;
use crate::{api::resources::platforms::views::ContainerView, realtime::topic::Topic};
use citadel_platforms::terminal::*;
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

static TERMINAL_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(32);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Container,
    Deployment,
    Stack,
    Task,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Start,
    Input,
    Resize,
}

impl ApplicationGroupReader {
    pub(super) async fn terminal_target(
        &self,
        p: &ActorPrincipal,
        g: &Group,
    ) -> Result<ContainerView, RealtimeReadError> {
        let container = if matches!(g.topic(), Topic::SwarmTaskExec { .. }) {
            let platform = g.id().ok_or(RealtimeReadError::Authorization)?;
            self.permission(
                p,
                ResourceType::Platform,
                Some(platform),
                Some(SpecificPermission::Terminal),
            )
            .await?;
            let task = g.reference().ok_or(RealtimeReadError::Authorization)?;
            let projection = self
                .platforms
                .get_swarm_task(platform, task)
                .await
                .map_err(failure)?
                .ok_or(RealtimeReadError::Authorization)?;
            let cancel = CancellationToken::new();
            let live = self
                .runtime
                .tasks(platform, &cancel)
                .await
                .map_err(failure)?
                .inspect_task(task, &cancel)
                .await
                .map_err(failure)?;
            let docker_id =
                citadel_platforms::validate_running_task(&projection, &live).map_err(failure)?;
            let target = self
                .statistics
                .task_container(platform, &live.node_id, docker_id)
                .await
                .map_err(failure)?
                .ok_or(RealtimeReadError::Authorization)?;
            self.platforms
                .get_container(target.id)
                .await
                .map(|value| {
                    value.map(crate::api::resources::platforms::views::ContainerView::from)
                })
                .map_err(failure)?
                .ok_or(RealtimeReadError::Authorization)?
        } else {
            let c = self
                .platforms
                .get_container_by_reference(g.reference().unwrap_or_default())
                .await
                .map(|value| {
                    value.map(crate::api::resources::platforms::views::ContainerView::from)
                })
                .map_err(failure)?
                .ok_or(RealtimeReadError::Authorization)?;
            let mut allowed = false;
            for (kind, id) in [
                (ResourceType::Platform, Some(c.platform_id)),
                (ResourceType::Deployment, c.deployment_id),
                (ResourceType::Stack, c.stack_id),
            ] {
                if let Some(id) = id
                    && self
                        .permission(p, kind, Some(id), Some(SpecificPermission::Terminal))
                        .await
                        .is_ok()
                {
                    allowed = true;
                    break;
                }
            }
            if !allowed {
                return Err(RealtimeReadError::Authorization);
            }
            c
        };
        if (container.is_system || container.system_role.is_some()) && !p.is_administrator() {
            return Err(RealtimeReadError::Authorization);
        }
        if container.projection_stale_since.is_some()
            || !container.state.eq_ignore_ascii_case("running")
        {
            return Err(failure(
                "The terminal target is not running or its node data is stale.",
            ));
        }
        Ok(container)
    }

    pub(super) async fn open_terminal(
        &self,
        p: &ActorPrincipal,
        g: &Group,
        shell: TerminalShell,
        cancel: &CancellationToken,
    ) -> Result<GroupTerminal, RealtimeReadError> {
        let admission = self
            .admission
            .try_enter("Container terminals")
            .ok_or_else(|| failure("Citadel is preparing an update. Try again later."))?;
        let permit = TERMINAL_SLOTS
            .try_acquire()
            .map_err(|_| failure("Terminal capacity exceeded."))?;
        // Subscribe before resolving the target. A session must never silently move
        // to a replacement container or continue using a stale node projection.
        let mut changes = self.realtime.as_ref().map(|hub| hub.subscribe());
        let target = self.terminal_target(p, g).await?;
        if !p.is_administrator() {
            let inspection = self
                .runtime
                .container_inspection(target.platform_id, target.docker_node_id.as_deref(), cancel)
                .await
                .map_err(failure)?
                .inspection(&target.container_id, cancel)
                .await
                .map_err(failure)?;
            if inspection["terminalRequiresAdministrator"] != false {
                return Err(RealtimeReadError::Authorization);
            }
        }
        let membership = if let Some(owner) = target.stack_id
            && self
                .permission(
                    p,
                    ResourceType::Platform,
                    Some(target.platform_id),
                    Some(SpecificPermission::Terminal),
                )
                .await
                .is_err()
            && self
                .stacks
                .get_authorized(p.actor_id, p.is_administrator(), owner)
                .await
                .map_err(failure)?
                .stack_source
                == citadel_stacks::StackSource::Host
        {
            if !exact_reference(g, &target) {
                return Err(RealtimeReadError::Authorization);
            }
            let fresh = self.terminal_target(p, g).await?;
            if fresh.id != target.id
                || fresh.stack_id != Some(owner)
                || fresh.container_id != target.container_id
            {
                return Err(RealtimeReadError::Authorization);
            }
            Some(owner)
        } else {
            None
        };
        let TerminalSession { input, mut output } = self
            .runtime
            .streams(target.platform_id, target.docker_node_id.as_deref())
            .container_terminal(&target.container_id, shell, cancel)
            .await
            .map_err(failure)?;
        // The socket also accepts generic input methods. Keep the guard
        // with the open session so no alternate invocation can bypass it.
        // Dropping the stream drops both queues and the runtime sender.
        let (input, mut guarded) = if membership.is_some() {
            let (sender, receiver) = input_channel();
            (sender, Some((receiver, input)))
        } else {
            (input, None)
        };
        let reader = self.clone();
        let principal = p.clone();
        let group = g.clone();
        let cancel = cancel.clone();
        let output = Box::pin(async_stream::try_stream! {
            let _admission = admission;
            let _permit=permit;
            loop {
                let (change, item, input) = tokio::select! {
                    biased;
                    () = cancel.cancelled() => break,
                    change = async { match &mut changes { Some(receiver) => receiver.recv().await, None => std::future::pending().await } } => (Some(change), None, None),
                    input = async {match &mut guarded {
                        Some((queue,_)) => queue.recv().await,
                        None => std::future::pending().await,
                    }} => match input {Some(input) => (None,None,Some(input)),None => break},
                    item = output.next() => match item { Some(item) => (None, Some(item),None), None => break },
                };
                if let Some(change) = change {
                    let change = change.map_err(failure)?;
                    if membership.is_none_or(|owner|change.resource_id!=owner)
                        && (change.platform_id != Some(target.platform_id) || change.event_kind != "runtimeChanged" || change.payload["dockerResourceType"] == "containerStats") { continue; }
                    let current = reader.terminal_target(&principal, &group).await?;
                    if membership.is_some_and(|owner|current.stack_id!=Some(owner)) || current.id != target.id || current.container_id != target.container_id || current.platform_id != target.platform_id || current.docker_node_id != target.docker_node_id {
                        Err(failure("The terminal target changed. Reconnect to the current container."))?;
                    }
                    continue;
                }
                if let Some(owner) = membership {
                    let current = reader.terminal_target(&principal, &group).await?;
                    if current.id != target.id || current.stack_id != Some(owner)
                        || current.container_id != target.container_id
                        || current.platform_id != target.platform_id || current.docker_node_id != target.docker_node_id {
                        Err(RealtimeReadError::Authorization)?;
                    }
                    if cancel.is_cancelled() {break;}
                    if let Some(input) = input {
                        let (_, sender) = guarded.as_ref().ok_or(RealtimeReadError::Authorization)?;
                        sender.try_send(input).map_err(failure)?;
                        continue;
                    }
                }
                let Some(item) = item else { continue };
                let bytes=match item.map_err(failure)? {
                    TerminalOutput::Data(bytes)=>bytes,
                    TerminalOutput::Exit(code)=>format!("\r\n[process exited: {code}]\r\n").into_bytes(),
                };
                yield ClientEvent::new("SendContainerExec",vec![json!(bytes)]);
            }
            yield ClientEvent::new("ContainerExecClosed", vec![json!(group.name)]);
        });
        Ok(GroupTerminal { input, output })
    }

    pub(super) async fn resolve_terminal_invocation(
        &self,
        p: &ActorPrincipal,
        method: &str,
        args: &[Value],
    ) -> Result<Option<TerminalInvocation>, RealtimeReadError> {
        let (owner, mode) = match method {
            "StartExecProcess" => (Owner::Container, Operation::Start),
            "SendExecInput" => (Owner::Container, Operation::Input),
            "ResizeExec" => (Owner::Container, Operation::Resize),
            "StartDeploymentExecProcess" => (Owner::Deployment, Operation::Start),
            "SendDeploymentExecInput" => (Owner::Deployment, Operation::Input),
            "ResizeDeploymentExec" => (Owner::Deployment, Operation::Resize),
            "StartStackExecProcess" => (Owner::Stack, Operation::Start),
            "SendStackExecInput" => (Owner::Stack, Operation::Input),
            "ResizeStackExec" => (Owner::Stack, Operation::Resize),
            "StartSwarmTaskExecProcess" => (Owner::Task, Operation::Start),
            "SendSwarmTaskExecInput" => (Owner::Task, Operation::Input),
            "ResizeSwarmTaskExec" => (Owner::Task, Operation::Resize),
            _ => return Ok(None),
        };
        let prefix = if matches!(owner, Owner::Stack | Owner::Task) {
            2
        } else {
            1
        };
        if args.len() != prefix + if mode == Operation::Resize { 3 } else { 2 } {
            return Err(RealtimeReadError::Authorization);
        }
        let text = |index: usize| args[index].as_str().ok_or(RealtimeReadError::Authorization);
        let session = text(prefix)?;
        let mut reference = text(0)?.to_owned();
        let mut expected_stack = None;
        if owner == Owner::Deployment {
            let id = Uuid::parse_str(&reference).map_err(failure)?;
            self.deployment_permission::<citadel_deployments::permissions::OpenDeploymentTerminal>(
                p, id,
            )
            .await?;
            reference = self
                .deployments
                .running_terminal_container(p.actor_id, p.is_administrator(), id)
                .await
                .map_err(failure)?
                .ok_or(RealtimeReadError::Authorization)?;
        } else if owner == Owner::Stack {
            let id = Uuid::parse_str(&reference).map_err(failure)?;
            self.permission(
                p,
                ResourceType::Stack,
                Some(id),
                Some(SpecificPermission::Terminal),
            )
            .await?;
            expected_stack = Some(id);
            reference = text(1)?.into();
        }
        if owner == Owner::Deployment
            && reference.len() == 64
            && reference.bytes().all(|c| c.is_ascii_hexdigit())
        {
            reference.truncate(12);
        }
        let name = if owner == Owner::Task {
            format!("swarm-task-exec:{}:{}:{session}", text(0)?, text(1)?)
        } else {
            format!(
                "container-exec:{}:{session}",
                reference.to_ascii_lowercase()
            )
        };
        let group = Group::parse(&name).ok_or(RealtimeReadError::Authorization)?;
        // Input is accepted only for this connection's already-open session. Do
        // not inspect Docker again for every keystroke; the stream fences target
        // changes and the connection periodically rechecks authorization.
        if mode == Operation::Start || expected_stack.is_some() {
            let target = self.terminal_target(p, &group).await?;
            if let Some(stack) = expected_stack
                && (target.stack_id != Some(stack)
                    || (!exact_reference(&group, &target)
                        && self
                            .stacks
                            .get_authorized(p.actor_id, p.is_administrator(), stack)
                            .await
                            .map_err(failure)?
                            .stack_source
                            == citadel_stacks::StackSource::Host))
            {
                return Err(RealtimeReadError::Authorization);
            }
        }
        let value = &args[prefix + 1];
        let action = match mode {
            Operation::Start => TerminalAction::Start(match value.as_str() {
                Some("sh") => TerminalShell::Sh,
                Some("bash") => TerminalShell::Bash,
                _ => return Err(failure("Unsupported terminal shell.")),
            }),
            Operation::Input => TerminalAction::Input(TerminalInput::Stdin(input_bytes(value)?)),
            Operation::Resize => TerminalAction::Input(TerminalInput::Resize {
                cols: value
                    .as_u64()
                    .and_then(|v| u16::try_from(v).ok())
                    .ok_or(RealtimeReadError::Authorization)?,
                rows: args[prefix + 2]
                    .as_u64()
                    .and_then(|v| u16::try_from(v).ok())
                    .ok_or(RealtimeReadError::Authorization)?,
            }),
        };
        if let TerminalAction::Input(input) = &action {
            input.validate().map_err(failure)?;
        }
        Ok(Some(TerminalInvocation { group, action }))
    }
}

pub(super) fn exact_reference(group: &Group, target: &ContainerView) -> bool {
    group.reference().is_some_and(|r| {
        Uuid::parse_str(r).ok() == Some(target.id)
            || (r.len() == 64 && r.eq_ignore_ascii_case(&target.container_id))
    })
}

fn input_bytes(value: &Value) -> Result<Vec<u8>, RealtimeReadError> {
    // JSON.stringify(Uint8Array) produces numeric object keys in the existing transport.
    let len = value
        .as_array()
        .map(Vec::len)
        .or_else(|| value.as_object().map(|o| o.len()))
        .ok_or(RealtimeReadError::Authorization)?;
    if len == 0 || len > MAX_TERMINAL_INPUT {
        return Err(failure("Terminal input exceeds the limit."));
    }
    (0..len)
        .map(|index| {
            let v = if value.is_array() {
                &value[index]
            } else {
                &value[index.to_string()]
            };
            v.as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .ok_or(RealtimeReadError::Authorization)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn existing_typed_array_and_plain_array_inputs_are_bounded_and_validated() {
        assert_eq!(input_bytes(&json!({"0":65,"1":10})).unwrap(), b"A\n");
        assert_eq!(input_bytes(&json!([65, 10])).unwrap(), b"A\n");
        for bad in [
            json!({"1":65}),
            json!([256]),
            json!([-1]),
            json!([]),
            json!(vec![0; MAX_TERMINAL_INPUT + 1]),
        ] {
            assert!(input_bytes(&bad).is_err());
        }
    }
}
