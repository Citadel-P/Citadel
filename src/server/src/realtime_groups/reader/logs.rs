use super::*;
use crate::{api::resources::platforms::views::ContainerView, realtime::topic::Topic};
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

enum LogStreamItem {
    Line(ClientEvent),
    Removed,
}

type ContainerLogStream =
    futures_util::stream::BoxStream<'static, Result<LogStreamItem, RealtimeReadError>>;
type ContainerLogStreams = tokio_stream::StreamMap<Uuid, ContainerLogStream>;

static LOG_STREAM_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(128);

impl ApplicationGroupReader {
    pub(super) async fn log_targets(
        &self,
        p: &ActorPrincipal,
        g: &Group,
    ) -> Result<Vec<ContainerView>, RealtimeReadError> {
        if matches!(g.topic(), Topic::StackLog(..)) {
            let id = g.id().ok_or(RealtimeReadError::Authorization)?;
            self.permission(
                p,
                ResourceType::Stack,
                Some(id),
                Some(SpecificPermission::Logs),
            )
            .await?;
            let stack = self
                .stacks
                .get_authorized(p.actor_id, p.is_administrator(), id)
                .await
                .map_err(failure)?;
            stack
                .platform_id
                .ok_or_else(|| failure("The Stack has no applied Platform."))?;
            let containers = self
                .platforms
                .list_stack_containers(id)
                .await
                .map(|value| {
                    value
                        .into_iter()
                        .map(crate::api::resources::platforms::views::ContainerView::from)
                        .collect::<Vec<_>>()
                })
                .map_err(failure)?;
            let containers: Vec<_> = containers
                .into_iter()
                .filter(|c| c.stack_id == Some(id) && c.state.eq_ignore_ascii_case("running"))
                .collect();
            if containers.len() > 32 {
                return Err(failure(
                    "At most 32 container log streams can be opened per Stack.",
                ));
            }
            return Ok(containers);
        }
        let container = self
            .platforms
            .get_container_by_reference(g.reference().unwrap_or_default())
            .await
            .map(|value| value.map(crate::api::resources::platforms::views::ContainerView::from))
            .map_err(failure)?
            .ok_or(RealtimeReadError::Authorization)?;
        for (kind, id) in [
            (ResourceType::Platform, Some(container.platform_id)),
            (ResourceType::Deployment, container.deployment_id),
            (ResourceType::Stack, container.stack_id),
        ] {
            if let Some(id) = id
                && self
                    .permission(p, kind, Some(id), Some(SpecificPermission::Logs))
                    .await
                    .is_ok()
            {
                return Ok(vec![container]);
            }
        }
        Err(RealtimeReadError::Authorization)
    }
    async fn verify_log_member(
        &self,
        p: &ActorPrincipal,
        owner: Option<Uuid>,
        row: Uuid,
        expected: &(String, Option<String>, String),
    ) -> Result<(), RealtimeReadError> {
        let id = owner.ok_or(RealtimeReadError::Authorization)?;
        self.permission(
            p,
            ResourceType::Stack,
            Some(id),
            Some(SpecificPermission::Logs),
        )
        .await?;
        let current = self
            .platforms
            .container_identity(row)
            .await
            .map_err(failure)?
            .ok_or(RealtimeReadError::Authorization)?;
        if current.stack_id != Some(id)
            || current.container_id != expected.0
            || current.docker_node_id != expected.1
        {
            return Err(RealtimeReadError::Authorization);
        }
        Ok(())
    }
    pub(super) async fn logs(
        &self,
        p: &ActorPrincipal,
        g: &Group,
        cancel: &CancellationToken,
    ) -> Result<Option<GroupStream>, RealtimeReadError> {
        if !matches!(g.topic(), Topic::ContainerLog(..) | Topic::StackLog(..)) {
            return Ok(None);
        }
        // Subscribe before reading the projection so changes during initialization
        // are not lost. Only new/replaced containers open a new daemon stream.
        let mut changes = self.realtime.as_ref().map(|hub| hub.subscribe());
        let targets = self.log_targets(p, g).await?;
        let owner = g
            .id()
            .filter(|_| matches!(g.topic(), Topic::StackLog(..)))
            .or_else(|| targets.first().and_then(|c| c.stack_id));
        // A separate Platform grant is independent of Stack membership.
        let via_stack = matches!(g.topic(), Topic::StackLog(..))
            || if let Some(target) = targets.first() {
                self.permission(
                    p,
                    ResourceType::Platform,
                    Some(target.platform_id),
                    Some(SpecificPermission::Logs),
                )
                .await
                .is_err()
            } else {
                false
            };
        let guarded = if let Some(id) = owner.filter(|_| via_stack) {
            self.stacks
                .get_authorized(p.actor_id, p.is_administrator(), id)
                .await
                .map_err(failure)?
                .stack_source
                == citadel_stacks::StackSource::Host
        } else {
            false
        };
        if guarded
            && !matches!(g.topic(), Topic::StackLog(..))
            && !targets
                .first()
                .is_some_and(|target| super::terminal::exact_reference(g, target))
        {
            return Err(RealtimeReadError::Authorization);
        }
        let platform_id = if matches!(g.topic(), Topic::StackLog(..)) {
            self.stacks
                .get_authorized(
                    p.actor_id,
                    p.is_administrator(),
                    g.id().ok_or(RealtimeReadError::Authorization)?,
                )
                .await
                .map_err(failure)?
                .platform_id
        } else {
            targets.first().map(|target| target.platform_id)
        };
        let mut streams = tokio_stream::StreamMap::new();
        let mut identities = BTreeMap::new();
        let mut retired = BTreeSet::new();
        for target in &targets {
            if guarded {
                self.verify_log_member(p, owner, target.id, &log_identity(target))
                    .await?;
            }
            streams.insert(
                target.id,
                self.open_log(target, matches!(g.topic(), Topic::StackLog(..)), cancel)
                    .await?,
            );
            identities.insert(target.id, log_identity(target));
        }
        let reader = self.clone();
        let principal = p.clone();
        let group = g.clone();
        let cancel = cancel.clone();
        let output: GroupStream = Box::pin(async_stream::try_stream! {
            loop {
                let (change,item)=tokio::select! {
                    biased;
                    ()=cancel.cancelled()=>break,
                    change=async {match &mut changes {Some(receiver)=>receiver.recv().await,None=>std::future::pending().await}}=>(Some(change),None),
                    Some(item)=streams.next(),if !streams.is_empty()=>(None,Some(item)),
                    else=>break,
                };
                if let Some(event)=match item {
                    Some((id,item))=>{
                        if guarded{
                            let identity=identities.get(&id).ok_or(RealtimeReadError::Authorization)?;
                            reader.verify_log_member(&principal,owner,id,identity).await?;
                        }
                        forward_log_item(id,item,&mut streams,&mut retired)?
                    },
                    None=>None,
                } {
                    yield event;
                }
                if let Some(change)=change {
                        let change=change.map_err(failure)?;
                        if change.platform_id!=platform_id || change.event_kind!="runtimeChanged" || change.payload["dockerResourceType"]=="containerStats" {continue;}
                        // Keep forwarding logs while the projection read is pending.
                        let read=reader.log_targets(&principal,&group);
                        tokio::pin!(read);
                        let targets=loop {
                            let (targets,item)=tokio::select! {
                                biased;
                                ()=cancel.cancelled()=>return,
                                targets=&mut read=>(Some(targets),None),
                                Some(item)=streams.next(),if !streams.is_empty()=>(None,Some(item)),
                            };
                            if let Some(targets)=targets {break targets;}
                            if let Some(event)=match item {
                                Some((id,item))=>{
                        if guarded{
                            let identity=identities.get(&id).ok_or(RealtimeReadError::Authorization)?;
                            reader.verify_log_member(&principal,owner,id,identity).await?;
                        }
                        forward_log_item(id,item,&mut streams,&mut retired)?
                    },
                                None=>None,
                            } {
                                yield event;
                            }
                        };
                        let targets=targets?;
                        identities.retain(|id,_|{
                            let keep=targets.iter().any(|t|t.id==*id);
                            if !keep {streams.remove(id);retired.remove(id);}
                            keep
                        });
                        for target in targets {
                            if target.projection_stale_since.is_some() {Err(failure("Container node data is stale."))?;}
                            let identity=log_identity(&target);
                            if identities.get(&target.id)!=Some(&identity) || (!retired.contains(&target.id) && !streams.contains_key(&target.id) && target.state.eq_ignore_ascii_case("running")) {
                                // Release the previous command/slot before opening its replacement.
                                streams.remove(&target.id);
                                retired.remove(&target.id);
                                if guarded{reader.verify_log_member(&principal,owner,target.id,&identity).await?;}
                                streams.insert(target.id,reader.open_log(&target,matches!(group.topic(), Topic::StackLog(..)),&cancel).await?);
                                identities.insert(target.id,identity);
                            }
                        }
                }
            }
        });
        Ok(Some(report_log_errors(output, g.name.clone())))
    }

    async fn open_log(
        &self,
        target: &ContainerView,
        stack: bool,
        cancel: &CancellationToken,
    ) -> Result<ContainerLogStream, RealtimeReadError> {
        let permit = LOG_STREAM_SLOTS
            .try_acquire()
            .map_err(|_| failure("Log stream capacity exceeded."))?;
        if target.projection_stale_since.is_some() {
            return Err(failure("Container node data is stale."));
        }
        let stream = self
            .runtime
            .streams(target.platform_id, target.docker_node_id.as_deref())
            .container_logs(&target.container_id, cancel)
            .await;
        let stream = match stream {
            Ok(stream) => stream,
            Err(error) if stack && removed_log_target(&error) => {
                return Ok(Box::pin(futures_util::stream::once(async {
                    Ok(LogStreamItem::Removed)
                })));
            }
            Err(error) => return Err(failure(error)),
        };
        let mut lines = log_lines(
            stream,
            if stack {
                Some(target.name.clone())
            } else {
                None
            },
        );
        Ok(Box::pin(async_stream::stream! {
            let _permit=permit;
            while let Some(line)=lines.next().await {yield line;}
        }))
    }
    pub(super) async fn log_invocation(
        &self,
        p: &ActorPrincipal,
        target: &str,
        args: &[Value],
    ) -> Result<Option<Group>, RealtimeReadError> {
        let [value] = args else { return Ok(None) };
        let Some(id) = value.as_str() else {
            return Ok(None);
        };
        let group = match target {
            "StartContainerLogs" => {
                let reference = if Uuid::parse_str(id).is_ok() {
                    id
                } else if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    &id[..12]
                } else {
                    id
                };
                Group::parse(&format!("container-log:{}", reference.to_ascii_lowercase()))
            }
            "StartStackLogs" => Group::parse(&format!("stack-log:{id}")),
            "StartDeploymentLogs" => {
                let id = Uuid::parse_str(id).map_err(|_| RealtimeReadError::Authorization)?;
                self.deployment_permission::<citadel_deployments::permissions::ViewDeploymentLogs>(
                    p, id,
                )
                .await?;
                let deployment = self
                    .deployments
                    .get_authorized(p.actor_id, p.is_administrator(), id)
                    .await
                    .map_err(failure)?;
                // Match the container selected by the Deployment read model, including
                // stopped containers: Docker retains their historical logs.
                let reference = deployment.docker_container_id.as_deref().ok_or_else(|| {
                    failure("The Deployment has no container available for logs.")
                })?;
                let reference = reference.get(..12).unwrap_or(reference);
                Group::parse(&format!("container-log:{}", reference.to_ascii_lowercase()))
            }
            _ => return Ok(None),
        };
        if let Some(group) = &group {
            self.log_targets(p, group).await?;
        }
        Ok(group)
    }
}

fn report_log_errors(mut stream: GroupStream, group: String) -> GroupStream {
    Box::pin(async_stream::stream! {
        while let Some(item) = stream.next().await {
            match item {
                Ok(event) => yield Ok(event),
                Err(error) => {
                    tracing::warn!(%group, %error, "Container log stream stopped");
                    yield Ok(ClientEvent::new("LogStreamError", vec![
                        json!(group),
                        json!("Log stream stopped. Reopen the Logs tab to retry."),
                    ]));
                    break;
                }
            }
        }
    })
}

fn log_identity(container: &ContainerView) -> (String, Option<String>, String) {
    (
        container.container_id.clone(),
        container.docker_node_id.clone(),
        container.name.clone(),
    )
}

// A removed member is not a failure of the parent Stack log subscription.
// Retire its exact identity until committed membership changes, without replaying
// unchanged streams on every platform event.
fn forward_log_item(
    id: Uuid,
    item: Result<LogStreamItem, RealtimeReadError>,
    streams: &mut ContainerLogStreams,
    retired: &mut BTreeSet<Uuid>,
) -> Result<Option<ClientEvent>, RealtimeReadError> {
    match item? {
        LogStreamItem::Line(event) => Ok(Some(event)),
        LogStreamItem::Removed => {
            streams.remove(&id);
            retired.insert(id);
            Ok(None)
        }
    }
}

fn removed_log_target(error: &citadel_platforms::RuntimeCapabilityError) -> bool {
    error.kind == citadel_platforms::RuntimeErrorKind::NotFound
}

fn log_lines(
    mut input: citadel_platforms::logs::RuntimeLogStream,
    name: Option<String>,
) -> ContainerLogStream {
    Box::pin(async_stream::try_stream! {
        let mut line=Vec::new();
        while let Some(chunk)=input.next().await {
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(error) if name.is_some() && removed_log_target(&error) => {
                    yield LogStreamItem::Removed;
                    return;
                }
                Err(error) => Err(failure(error))?,
            };
            let mut chunk=bytes::Bytes::from(chunk);
            while !chunk.is_empty() {
                let count=chunk.iter().position(|b|*b==b'\n').map_or(chunk.len(),|index|index+1);
                let segment=chunk.split_to(count);
                if line.len()+segment.len()>citadel_platforms::logs::MAX_LOG_FRAME {Err(failure("Log line exceeds the limit."))?;}
                line.extend_from_slice(&segment);
                drop(segment);
                if chunk.is_empty(){chunk=bytes::Bytes::new();}
                if line.last()==Some(&b'\n') {
                    let event=log_event(&line,name.as_deref());
                    citadel_runtime::reset_stream_buffer(&mut line);
                    yield LogStreamItem::Line(event);
                }
            }
        }
        if !line.is_empty(){line.push(b'\n');let event=log_event(&line,name.as_deref());drop(line);yield LogStreamItem::Line(event);}
    })
}

fn log_event(line: &[u8], name: Option<&str>) -> ClientEvent {
    if let Some(name) = name {
        // Keep the Docker timestamp first for the existing viewer's date and container filters.
        let offset = line.iter().position(|b| *b == b' ').map_or(0, |p| p + 1);
        let mut value = Vec::with_capacity(line.len() + name.len() + 3);
        value.extend_from_slice(&line[..offset]);
        value.push(b'[');
        value.extend_from_slice(name.as_bytes());
        value.extend_from_slice(b"] ");
        value.extend_from_slice(&line[offset..]);
        ClientEvent::new("SendStackLogs", vec![json!(value)])
    } else {
        ClientEvent::new("SendContainerLogs", vec![json!(line)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn removed_stack_member_retires_only_its_stream_and_releases_resources() {
        let id = Uuid::now_v7();
        let other = Uuid::now_v7();
        let mut streams = ContainerLogStreams::new();
        let mut retired = BTreeSet::new();
        let dropped = CancellationToken::new();
        let guard = dropped.clone().drop_guard();
        streams.insert(
            id,
            Box::pin(async_stream::stream! {
                let _guard = guard;
                yield Ok(LogStreamItem::Removed);
                std::future::pending::<()>().await;
            }) as ContainerLogStream,
        );
        streams.insert(
            other,
            Box::pin(futures_util::stream::pending()) as ContainerLogStream,
        );
        let (id, item) = streams.next().await.unwrap();
        assert!(
            forward_log_item(id, item, &mut streams, &mut retired)
                .unwrap()
                .is_none()
        );
        assert!(dropped.is_cancelled());
        assert_eq!(streams.len(), 1);
        assert!(streams.contains_key(&other));
        assert!(retired.contains(&id));
    }

    #[tokio::test]
    async fn only_missing_stack_members_are_retired_other_failures_stay_visible() {
        use citadel_platforms::{RuntimeCapabilityError, RuntimeErrorKind};
        for stack in [false, true] {
            for kind in [
                RuntimeErrorKind::NotFound,
                RuntimeErrorKind::PermissionDenied,
                RuntimeErrorKind::Authentication,
                RuntimeErrorKind::Unavailable,
                RuntimeErrorKind::Conflict,
                RuntimeErrorKind::InvalidRequest,
            ] {
                let input = futures_util::stream::iter([Err(RuntimeCapabilityError::new(
                    kind, "failure", false,
                ))]);
                let mut lines = log_lines(Box::pin(input), stack.then(|| "web".into()));
                let item = lines.next().await.unwrap();
                if stack && kind == RuntimeErrorKind::NotFound {
                    assert!(matches!(item, Ok(LogStreamItem::Removed)));
                } else {
                    assert!(item.is_err());
                }
                assert!(lines.next().await.is_none());
            }
        }
    }
    #[tokio::test]
    async fn log_failure_is_reported_to_its_group_without_closing_realtime() {
        let stream: GroupStream = Box::pin(futures_util::stream::iter([
            Ok(log_event(b"date first\n", None)),
            Err(failure("Edge output limit exceeded")),
        ]));
        let events: Vec<_> = report_log_errors(stream, "container-log:abcdef123456".into())
            .collect()
            .await;
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].as_ref().unwrap().target, "SendContainerLogs");
        let error = events[1].as_ref().unwrap();
        assert_eq!(error.target, "LogStreamError");
        assert_eq!(error.arguments[0], "container-log:abcdef123456");
        assert!(
            error.arguments[1]
                .as_str()
                .unwrap()
                .contains("Reopen the Logs tab")
        );
    }
    #[tokio::test]
    async fn stack_lines_preserve_timestamp_filter_prefix_and_split_utf8_including_final_line() {
        let input = "2026-09-06T12:00:00Z héllo\n2026-09-06T12:00:01Z final".as_bytes();
        let chunks = input.iter().map(|b| Ok(vec![*b])).collect::<Vec<_>>();
        let output: Vec<_> = log_lines(
            Box::pin(futures_util::stream::iter(chunks)),
            Some("web".into()),
        )
        .collect()
        .await;
        assert_eq!(output.len(), 2);
        for (item, expected) in output.into_iter().zip([
            "2026-09-06T12:00:00Z [web] héllo\n",
            "2026-09-06T12:00:01Z [web] final\n",
        ]) {
            let LogStreamItem::Line(event) = item.unwrap() else {
                panic!("expected log line")
            };
            assert_eq!(event.target, "SendStackLogs");
            let data: Vec<u8> = serde_json::from_value(event.arguments[0].clone()).unwrap();
            assert_eq!(String::from_utf8(data).unwrap(), expected);
        }
    }
    #[tokio::test]
    async fn container_lines_keep_the_existing_viewer_payload_and_reject_unbounded_lines() {
        let output = log_lines(
            Box::pin(futures_util::stream::iter([Ok(b"date line\n".to_vec())])),
            None,
        )
        .next()
        .await
        .unwrap()
        .unwrap();
        let LogStreamItem::Line(output) = output else {
            panic!("expected log line")
        };
        assert_eq!(output.target, "SendContainerLogs");
        assert_eq!(output.arguments[0], json!(b"date line\n".to_vec()));
        let output = log_lines(
            Box::pin(futures_util::stream::iter([Ok(vec![
                b'x';
                citadel_platforms::logs::MAX_LOG_FRAME
                    + 1
            ])])),
            None,
        )
        .next()
        .await
        .unwrap();
        assert!(output.is_err());
    }
}
