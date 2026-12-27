//! Two-message admission for the dedicated Host RPC. Core keeps the
//! durable dispatch fence. Losing an Agent process also loses its pending
//! challenges, so an execute message cannot resume after restart.
use super::{HostCompletion, HostExecutor, HostLaunch, MAX_HOST_PAYLOAD, wire::VERSION};
use citadel_contracts::citadel::stacks::v1::{
    HostMutationAction as Action, HostMutationRequest as Request, HostMutationResponse as Response,
};
use citadel_stacks::{StackError, host::*};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Mutation {
    State(ControlPermit),
    Save {
        permit: SavePermit,
        request: EditRequest,
        expected: EditedFile,
    },
    Deploy(HostLaunch),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Completion {
    State { id: String, verified: bool },
    Save(SaveStatus),
    Deploy(HostCompletion),
}
fn denied() -> StackError {
    StackError::Forbidden
}
fn valid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|v| !v.is_nil() && v.to_string() == id)
}

impl Mutation {
    pub fn prepare(
        &self,
        target: &Target,
        job: Uuid,
        fence: Uuid,
        session: String,
    ) -> Result<(Request, Vec<u8>), StackError> {
        let link = target.link.as_ref().ok_or_else(denied)?;
        let (action, permit, expires) = match self {
            Self::State(plan) => (Action::State, plan.permit, plan.expires),
            Self::Save { permit, .. } => (Action::Save, permit.permit, permit.expires),
            Self::Deploy(plan) => (
                if plan.rollback.is_some() {
                    Action::Rollback
                } else {
                    Action::Apply
                },
                plan.permit,
                plan.expires,
            ),
        };
        let plan = serde_json::to_vec(&(self, &target.directories)).map_err(|_| denied())?;
        if plan.len() > MAX_HOST_PAYLOAD {
            return Err(denied());
        }
        let request = Request {
            version: VERSION,
            action: action as i32,
            platform_id: target.platform.to_string(),
            daemon_id: target.daemon.clone(),
            session_id: session,
            generation: link.generation.to_string(),
            job: job.to_string(),
            fence: fence.to_string(),
            permit: permit.to_string(),
            policy_revision: target.policy_revision,
            expires,
            plan_digest: Sha256::digest(&plan).to_vec(),
            challenge: String::new(),
            plan: vec![],
        };
        Ok((request, plan))
    }
}
pub fn validate_response(request: &Request, response: &Response) -> Result<(), StackError> {
    if response.version != VERSION
        || request.action != response.action
        || request.job != response.job
        || request.permit != response.permit
        || request.session_id != response.session_id
        || !valid(&response.challenge)
        || response.result.len() > MAX_HOST_PAYLOAD
        || (if request.challenge.is_empty() {
            !response.result.is_empty()
        } else {
            request.challenge != response.challenge || response.result.is_empty()
        })
    {
        return Err(denied());
    }
    Ok(())
}

#[derive(Default)]
pub struct Admission {
    tickets: Mutex<BTreeMap<String, (Request, bool)>>,
}
impl Admission {
    fn consume(
        &self,
        request: &mut Request,
        platform: Uuid,
        session: &str,
    ) -> Result<Option<(Mutation, Vec<HostDirectory>)>, StackError> {
        let now = chrono::Utc::now().timestamp();
        let action = Action::try_from(request.action).map_err(|_| denied())?;
        if request.version != VERSION
            || action == Action::Unspecified
            || platform.is_nil()
            || request.platform_id != platform.to_string()
            || request.session_id != session
            || request.daemon_id.is_empty()
            || request.daemon_id.len() > 256
            || request.expires <= now
            || request.expires > now + 60
            || request.policy_revision < 0
            || request.plan_digest.len() != 32
            || request.plan.len() > MAX_HOST_PAYLOAD
            || ![
                &request.job,
                &request.permit,
                &request.generation,
                &request.fence,
            ]
            .into_iter()
            .all(|i| valid(i))
        {
            return Err(denied());
        }
        let mut tickets = self.tickets.lock().map_err(|_| denied())?;
        tickets.retain(|_, (r, _)| r.expires > now);
        if request.challenge.is_empty() {
            if !request.plan.is_empty()
                || tickets.len() >= 256
                || tickets.values().any(|(r, _)| {
                    r.job == request.job || r.fence == request.fence || r.permit == request.permit
                })
            {
                return Err(denied());
            }
            request.challenge = Uuid::now_v7().to_string();
            tickets.insert(request.challenge.clone(), (request.clone(), false));
            return Ok(None);
        }
        let bytes = zeroize::Zeroizing::new(std::mem::take(&mut request.plan));
        let (saved, spent) = tickets.get_mut(&request.challenge).ok_or_else(denied)?;
        if *spent || saved != request || request.plan_digest != Sha256::digest(&*bytes).to_vec() {
            return Err(denied());
        }
        *spent = true;
        drop(tickets);
        let (mutation, directories): (Mutation, Vec<HostDirectory>) =
            serde_json::from_slice(&bytes).map_err(|_| denied())?;
        if directories.len() > 1 || directories.iter().any(|d| d.identity.is_none()) {
            return Err(denied());
        }
        match &mutation {
            Mutation::Save {
                permit,
                request: edit,
                ..
            } if action == Action::Save
                && permit.permit.to_string() == request.permit
                && permit.claim.to_string() == request.job
                && permit.fence.to_string() == request.fence
                && permit.platform == platform
                && permit.daemon == request.daemon_id
                && permit.generation == edit.link.generation
                && permit.generation.to_string() == request.generation
                && permit.expires == request.expires => {}
            Mutation::State(plan)
                if action == Action::State
                    && plan.platform == platform
                    && plan.permit.to_string() == request.permit
                    && plan.fence.to_string() == request.fence
                    && plan.job.to_string() == request.job
                    && plan.batch.daemon == request.daemon_id
                    && plan.batch.link.generation.to_string() == request.generation
                    && plan.expires == request.expires => {}
            Mutation::Deploy(plan)
                if matches!(action, Action::Apply | Action::Rollback)
                    && plan.rollback.is_some() == (action == Action::Rollback)
                    && plan.permit.to_string() == request.permit
                    && plan.platform == platform
                    && plan.policy_revision == request.policy_revision
                    && plan.job.to_string() == request.job
                    && plan.fence.to_string() == request.fence
                    && plan.daemon == request.daemon_id
                    && plan.link.generation.to_string() == request.generation
                    && plan.expires == request.expires => {}
            _ => return Err(denied()),
        }
        Ok(Some((mutation, directories)))
    }
    pub async fn handle(
        &self,
        executor: &HostExecutor,
        mut request: Request,
        platform: Uuid,
        session: &str,
        cancel: CancellationToken,
    ) -> Result<Response, StackError> {
        let mutation = self.consume(&mut request, platform, session)?;
        let result = if let Some((op, directories)) = mutation {
            let executor = executor.clone().with_directories(directories);
            let result = match op {
                Mutation::Save {
                    permit,
                    request,
                    expected,
                } => Completion::Save(executor.save(permit, request, expected, cancel).await?),
                Mutation::State(plan) => Completion::State {
                    id: plan.id.clone(),
                    verified: executor.control(plan, cancel).await?,
                },
                Mutation::Deploy(plan) => Completion::Deploy(executor.launch(plan, cancel).await?),
            };
            serde_json::to_vec(&result).map_err(|_| denied())?
        } else {
            vec![]
        };
        if result.len() > MAX_HOST_PAYLOAD {
            return Err(denied());
        }
        Ok(Response {
            version: VERSION,
            action: request.action,
            job: request.job,
            permit: request.permit,
            session_id: request.session_id,
            challenge: request.challenge,
            result,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Uuid, Request, Vec<u8>) {
        let platform = Uuid::now_v7();
        let job = Uuid::now_v7();
        let fence = Uuid::now_v7();
        let link = LinkIdentity {
            private_inputs: Default::default(),
            generation: Uuid::now_v7(),
            sequence: 1,
            tree: "tree".into(),
            mapping: "mapping".into(),
        };
        let approval = Uuid::now_v7();
        let target = Target {
            directories: vec![HostDirectory {
                preview_revision: None,
                project: vec![],
                approval,
                id: format!("project-{}", approval.simple()),
                path: "/opt/stacks".into(),
                identity: Some("1:2".into()),
            }],
            platform,
            daemon: "engine".into(),
            link: Some(link.clone()),
            policy_revision: 2,
        };
        let action=Mutation::Save{
            permit:SavePermit{platform,daemon:target.daemon.clone(),claim:job,generation:link.generation,permit:Uuid::now_v7(),fence,expires:chrono::Utc::now().timestamp()+20},
            request:EditRequest{index:0,selection:serde_json::from_value(serde_json::json!({"rootId":"apps","projectDirectory":"photos","projectName":"photos","composePaths":["compose.yaml"],"envMode":"None"})).unwrap(),link,candidate:Some("services: {}".into())},
            expected:EditedFile{original:HostFile{input:Input{optional:false,role:"compose".into(),path:"compose.yaml".into(),identity:"leaf".into(),contents:Some("services: {}".into())},parent:"directory".into(),writable:true},proposed:None}
        };
        let (header, bytes) = action.prepare(&target, job, fence, "edge".into()).unwrap();
        (platform, header, bytes)
    }
    #[test]
    fn host_mutation_is_one_use_and_bound_to_the_original_agent_session() {
        let admission = Admission::default();
        let (platform, mut header, bytes) = fixture();
        assert!(
            admission
                .consume(&mut header.clone(), platform, "old")
                .is_err()
        );
        assert!(
            admission
                .consume(&mut header.clone(), Uuid::now_v7(), "edge")
                .is_err()
        );
        let mut malformed = header.clone();
        malformed.action = 0;
        assert!(admission.consume(&mut malformed, platform, "edge").is_err());
        malformed.action = header.action;
        malformed.version = 0;
        assert!(admission.consume(&mut malformed, platform, "edge").is_err());
        assert!(
            admission
                .consume(&mut header, platform, "edge")
                .unwrap()
                .is_none()
        );
        let mut duplicate = header.clone();
        duplicate.challenge.clear();
        assert!(admission.consume(&mut duplicate, platform, "edge").is_err());
        header.plan = bytes;
        assert!(
            Admission::default()
                .consume(&mut header.clone(), platform, "edge")
                .is_err()
        );
        let mut altered = header.clone();
        altered.plan.push(0);
        assert!(admission.consume(&mut altered, platform, "edge").is_err());
        altered = header.clone();
        altered.policy_revision += 1;
        assert!(admission.consume(&mut altered, platform, "edge").is_err());
        assert!(matches!(
            admission.consume(&mut header.clone(), platform, "edge"),
            Ok(Some((Mutation::Save { .. }, entries))) if entries.len() == 1 && entries[0].identity.as_deref() == Some("1:2")
        ));
        assert!(admission.consume(&mut header, platform, "edge").is_err());
    }
    #[test]
    fn host_completion_requires_nonempty_result_and_exact_job_and_challenge() {
        let (_, mut header, _) = fixture();
        let mut result = Response {
            version: VERSION,
            action: header.action,
            session_id: header.session_id.clone(),
            job: header.job.clone(),
            permit: header.permit.clone(),
            challenge: Uuid::now_v7().to_string(),
            result: vec![],
        };
        assert!(validate_response(&header, &result).is_ok());
        header.challenge = result.challenge.clone();
        assert!(validate_response(&header, &result).is_err());
        result.result = serde_json::to_vec(&Completion::Save(SaveStatus::Saved)).unwrap();
        assert!(validate_response(&header, &result).is_ok());
        result.job = Uuid::now_v7().to_string();
        assert!(validate_response(&header, &result).is_err());
    }
}
