//! Closed, versioned Host source requests. No argument is a Docker command,
//! executor path or filesystem operation.
use super::{Read, Reply};
use citadel_contracts::citadel::stacks::v1::{
    HostSourceAction as Action, HostSourceRequest, HostSourceResponse,
};
use citadel_stacks::{StackError, host::HostDirectory};
use uuid::Uuid;

pub(super) const VERSION: u32 = 4;

// Leave space for the request, command, routing and transport envelopes.
pub const MAX_HOST_PAYLOAD: usize = 15 * 1024 * 1024;
/// Release gate. The shipped Core and Agent must both have live parity
/// evidence before the first remote read is available.
pub const AGENT_READ_VERIFIED: bool = citadel_stacks::host::HOST_INTEGRATION;

impl Read {
    pub(super) fn validate_directories(
        &self,
        directories: &[HostDirectory],
    ) -> Result<(), StackError> {
        match directories {
            [] => Ok(()),
            [project]
                if !matches!(
                    self,
                    Self::Roots | Self::Discover { .. } | Self::PreviewFile(_)
                ) && project.identity.is_some() =>
            {
                Ok(())
            }
            _ => Err(StackError::Forbidden),
        }
    }

    fn action(&self) -> Action {
        match self {
            Self::Roots => Action::Roots,
            Self::PreviewFile(_) => Action::PreviewFile,
            Self::Input { .. } => Action::ReadInput,
            Self::Inventory(_) => Action::Inventory,
            Self::Members(_) => Action::Members,
            Self::Admit { .. } => Action::Admit,
            Self::Frozen { .. } => Action::Frozen,
            Self::Recover(_) => Action::Recover,
            Self::Receipts { .. } => Action::Receipts,
            Self::Edit(_) => Action::Edit,
            Self::Discover { .. } => Action::Discover,
            Self::Link { .. } => Action::Link,
            Self::Inspect { .. } => Action::Inspect,
            Self::Scan { .. } => Action::Scan,
            Self::Review { .. } => Action::Review,
            Self::Observe { .. } => Action::Observe,
        }
    }

    pub fn to_request(
        &self,
        platform: Uuid,
        daemon: &str,
        session: &str,
        directories: &[HostDirectory],
    ) -> Result<HostSourceRequest, StackError> {
        let selection =
            serde_json::to_vec(&(self, directories)).map_err(|_| StackError::Forbidden)?;
        if selection.len() > MAX_HOST_PAYLOAD
            || daemon.is_empty()
            || daemon.len() > 256
            || session.len() > 64
            || platform.is_nil()
        {
            return Err(StackError::Forbidden);
        }
        Ok(HostSourceRequest {
            version: VERSION,
            action: self.action() as i32,
            request_id: Uuid::now_v7().to_string(),
            platform_id: platform.to_string(),
            daemon_id: daemon.to_owned(),
            session_id: session.to_owned(),
            selection,
        })
    }

    pub fn from_request(
        request: &HostSourceRequest,
        platform: Uuid,
        session: &str,
    ) -> Result<(Self, Vec<HostDirectory>), StackError> {
        if request.version != VERSION
            || request.action == 0
            || request.selection.len() > MAX_HOST_PAYLOAD
            || platform.is_nil()
            || request.platform_id != platform.to_string()
            || request.session_id != session
            || session.len() > 64
            || request.daemon_id.is_empty()
            || request.daemon_id.len() > 256
            || !Uuid::parse_str(&request.request_id)
                .is_ok_and(|id| !id.is_nil() && id.to_string() == request.request_id)
        {
            return Err(StackError::Forbidden);
        }
        let (read, directories): (Self, Vec<HostDirectory>) =
            serde_json::from_slice(&request.selection).map_err(|_| StackError::Forbidden)?;
        if request.action != read.action() as i32 {
            return Err(StackError::Forbidden);
        }
        read.validate_directories(&directories)?;
        Ok((read, directories))
    }
}

impl Reply {
    pub fn into_response(
        self,
        request: HostSourceRequest,
    ) -> Result<HostSourceResponse, StackError> {
        let result = serde_json::to_vec(&self).map_err(|_| StackError::Forbidden)?;
        if result.len() > MAX_HOST_PAYLOAD {
            return Err(StackError::Forbidden);
        }
        Ok(HostSourceResponse {
            version: VERSION,
            action: request.action,
            request_id: request.request_id,
            session_id: request.session_id,
            result,
        })
    }

    pub fn from_response(
        response: HostSourceResponse,
        action: i32,
        request: &str,
        session: &str,
    ) -> Result<Self, StackError> {
        if response.version != VERSION
            || response.action != action
            || action == 0
            || response.request_id != request
            || response.session_id != session
            || response.result.len() > MAX_HOST_PAYLOAD
        {
            return Err(StackError::ProjectIdentityChanged);
        }
        let reply: Self = serde_json::from_slice(&response.result)
            .map_err(|_| StackError::ProjectIdentityChanged)?;
        match (&reply, Action::try_from(action)) {
            (Self::FilePreview(_), Ok(Action::PreviewFile))
            | (Self::Input(_), Ok(Action::ReadInput))
            | (Self::Inventory(_), Ok(Action::Inventory))
            | (Self::Admitted, Ok(Action::Admit))
            | (Self::Roots(_), Ok(Action::Roots))
            | (Self::Recovery(_), Ok(Action::Recover))
            | (Self::ChangedReceipt(_), Ok(Action::Receipts))
            | (Self::CheckedMembers(_), Ok(Action::Members))
            | (Self::Edit(_), Ok(Action::Edit))
            | (Self::Projects(_), Ok(Action::Discover))
            | (
                Self::Capture(_),
                Ok(Action::Link | Action::Review | Action::Inspect | Action::Frozen),
            )
            | (Self::Scan { .. }, Ok(Action::Scan))
            | (Self::Observation(_), Ok(Action::Observe)) => Ok(reply),
            _ => Err(StackError::ProjectIdentityChanged),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_directories_need_a_verified_identity_for_project_reads() {
        let platform = Uuid::now_v7();
        for session in ["", "edge-session"] {
            let approval = Uuid::now_v7();
            let mut directory = HostDirectory {
                preview_revision: None,
                project: vec![],
                approval,
                id: format!("project-{}", approval.simple()),
                path: "/opt/stacks".into(),
                identity: None,
            };
            let request = |op: Read, entry: &HostDirectory| {
                let wire = op
                    .to_request(platform, "engine", session, std::slice::from_ref(entry))
                    .unwrap();
                Read::from_request(&wire, platform, session).map(|(_, roots)| roots)
            };
            let discover = || Read::Discover {
                root: "apps".into(),
            };
            let inventory = || {
                Read::Inventory(serde_json::from_value(serde_json::json!({
                "rootId": format!("project-{}", approval.simple()), "projectDirectory":"stacks",
                "projectName":"stacks","composePaths":["compose.yaml"],"envMode":"None"
            })).unwrap())
            };
            assert!(request(Read::Roots, &directory).is_err());
            assert!(request(inventory(), &directory).is_err());
            directory.identity = Some("1:2".into());
            assert!(request(Read::Roots, &directory).is_err());
            assert!(request(discover(), &directory).is_err());
            assert!(request(inventory(), &directory).unwrap() == [directory]);
        }
    }

    #[test]
    fn host_read_requires_version_operation_target_and_live_session() {
        let platform = Uuid::now_v7();
        let request = Read::Roots
            .to_request(platform, "local", "session-a", &[])
            .unwrap();
        assert!(Read::from_request(&request, platform, "session-a").is_ok());
        assert!(Read::from_request(&request, platform, "session-b").is_err());
        assert!(Read::from_request(&request, Uuid::now_v7(), "session-a").is_err());
        for (version, action) in [
            (0, request.action),
            (1, request.action),
            (2, request.action),
            (3, request.action),
            (VERSION, 0),
            (VERSION, Action::Review as i32),
        ] {
            let changed = HostSourceRequest {
                version,
                action,
                ..request.clone()
            };
            assert!(Read::from_request(&changed, platform, "session-a").is_err());
        }
        let result = Reply::Roots(vec![citadel_stacks::host::HostRoot {
            id: "apps".into(),
            can_render: true,
            writable: false,
        }])
        .into_response(request.clone())
        .unwrap();
        let matches = |response| {
            Reply::from_response(response, request.action, &request.request_id, "session-a")
        };
        assert!(matches(result.clone()).is_ok());
        assert!(
            matches(HostSourceResponse {
                session_id: "session-b".into(),
                ..result.clone()
            })
            .is_err()
        );
        assert!(
            matches(HostSourceResponse {
                request_id: Uuid::now_v7().to_string(),
                ..result
            })
            .is_err()
        );
    }
}
