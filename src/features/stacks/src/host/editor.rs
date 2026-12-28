use super::{Capture, HostSpec, Input, LinkIdentity, SourceCaller, Target};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HostFile {
    pub input: Input,
    pub parent: String,
    pub writable: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditRequest {
    pub selection: HostSpec,
    pub link: LinkIdentity,
    pub index: usize,
    pub candidate: Option<String>,
}
impl Drop for EditRequest {
    fn drop(&mut self) {
        self.candidate.zeroize();
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EditedFile {
    pub original: HostFile,
    pub proposed: Option<Capture>,
}
pub struct FileView {
    pub contents: String,
    pub original: Option<String>,
    pub guard: Uuid,
    pub version: i64,
    pub writable: bool,
}

pub struct EditorContext {
    pub target: Target,
    pub selection: Option<HostSpec>,
    pub inputs: Vec<super::ProjectFile>,
    pub pending_save: Option<Uuid>,
}

#[derive(Serialize)]
pub struct SaveFile {
    pub file: Uuid,
    pub operation: Uuid,
    pub guard: Uuid,
    pub review: Option<Uuid>,
    pub version: i64,
    pub contents: String,
}
impl Drop for SaveFile {
    fn drop(&mut self) {
        self.contents.zeroize();
    }
}
pub struct SaveReview {
    pub operation: Uuid,
    pub review: Option<Uuid>,
    pub status: SaveStatus,
    pub changed: Vec<String>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum SaveStatus {
    Review,
    Prepared,
    Replacing,
    Saved,
    Conflict,
    Unknown,
    Rejected,
    Resolved,
}
impl SaveStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Review => "Review",
            Self::Prepared => "Prepared",
            Self::Replacing => "Replacing",
            Self::Saved => "Saved",
            Self::Conflict => "Conflict",
            Self::Unknown => "Unknown",
            Self::Rejected => "Rejected",
            Self::Resolved => "Resolved",
        }
    }
}
pub struct SaveClaim {
    pub id: Uuid,
    pub operation: Uuid,
    pub fence: Uuid,
    pub stack: Uuid,
    pub caller: SourceCaller,
    pub target: Target,
    pub edit: EditedFile,
}
pub enum SaveResult {
    Status(SaveReview),
    Claim(Box<SaveClaim>),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavePermit {
    pub claim: Uuid,
    pub generation: Uuid,
    pub permit: Uuid,
    pub fence: Uuid,
    pub daemon: String,
    pub platform: Uuid,
    pub expires: i64,
}

impl LinkIdentity {
    pub fn file_id(&self, path: &str) -> Uuid {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(self.generation.as_bytes());
        hash.update(path.as_bytes());
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&hash.finalize()[..16]);
        Uuid::from_bytes(bytes)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryRequest {
    pub claim: Uuid,
    pub link: LinkIdentity,
    pub selection: HostSpec,
    pub document: RecoveryDocument,
}

/// A displaced copy can change after the original selector has been removed.
/// Recovery never authorizes the executor to follow a retired path.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecoveryDocument {
    Selected(usize),
    Retired,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryObservation {
    pub claim: Uuid,
    pub current: Option<HostFile>,
    pub displaced: Option<Input>,
}

/// Private, bounded proof of the inode displaced by a completed save. The
/// receipt is stored encrypted with the operation, never as a public digest.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplacedReceipt {
    pub claim: Uuid,
    pub generation: Uuid,
    pub root: String,
    pub original: [u8; 32],
}
impl DisplacedReceipt {
    pub fn fingerprint(input: &Input) -> Result<[u8; 32], crate::StackError> {
        use sha2::{Digest, Sha256};
        // renameat2 changes ctime. Dev, inode, length, mtime, link count and
        // actual bytes must still agree. Check the contents even if an editor
        // restored timestamps.
        let fields = input.identity.split(':').collect::<Vec<_>>();
        let mut digest = Sha256::new();
        if fields.len() == 8 {
            for i in [0, 1, 2, 5, 6, 7] {
                digest.update(fields[i]);
                digest.update([0]);
            }
        } else {
            digest.update(input.identity.as_bytes());
        }
        digest.update(
            input
                .contents
                .as_deref()
                .ok_or(crate::StackError::ProjectIdentityChanged)?
                .as_bytes(),
        );
        Ok(digest.finalize().into())
    }
}
