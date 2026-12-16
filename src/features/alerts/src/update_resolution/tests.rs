use super::*;
use serde_json::json;

fn stack_image() -> AppliedStackImage {
    AppliedStackImage {
        service: "web".into(),
        image: "nginx:alpine".into(),
        applied: AppliedImage {
            digest: "sha256:abc".into(),
            remote_digest: Some("sha256:index".into()),
            update_available: false,
        },
        checked_at: Utc::now(),
    }
}

#[test]
fn image_resolution_requires_every_service_and_exact_image_identity() {
    let now = Utc::now();
    let state = VerifiedUpdate::StackImages(vec![stack_image()]);
    let target =
        json!({"ServiceName":"web", "ImageName":"nginx:alpine", "LatestDigest":"sha256:abc"});
    assert_eq!(
        state.resolution(&json!({"Updates":[target.clone()]}), now),
        Some(UpdateResolution::Applied)
    );
    for other in [
        json!({"ServiceName":"db", "ImageName":"nginx:alpine", "LatestDigest":"sha256:abc"}),
        json!({"ServiceName":"web", "ImageName":"nginx:stable", "LatestDigest":"sha256:abc"}),
        json!({"ServiceName":"web", "ImageName":"nginx:alpine", "LatestDigest":"sha256:newer"}),
    ] {
        assert_eq!(
            state.resolution(&json!({"Updates":[target.clone(), other]}), now),
            None
        );
    }
    for info in [json!({}), json!({"Updates":[]}), json!({"Updates":[{}]})] {
        assert_eq!(state.resolution(&info, now), None);
    }
}

#[test]
fn retired_stack_target_requires_a_fresh_check_and_a_changed_baseline() {
    let image = stack_image();
    let before = image.checked_at - chrono::Duration::seconds(1);
    let state = VerifiedUpdate::StackImages(vec![image.clone()]);
    let mut info = json!({"Updates":[{
        "ServiceName":"web", "ImageName":"nginx:alpine",
        "CurrentDigest":"sha256:old", "LatestDigest":"sha256:intermediate"
    }]});
    assert_eq!(
        state.resolution(&info, before),
        Some(UpdateResolution::StackTargetChanged)
    );
    assert_eq!(state.resolution(&info, image.checked_at), None);
    for remote in [None, Some(String::new())] {
        let mut incomplete = image.clone();
        incomplete.applied.remote_digest = remote;
        assert_eq!(
            VerifiedUpdate::StackImages(vec![incomplete]).resolution(&info, before),
            None
        );
    }
    for previous in ["", "nginx@sha256:ABC"] {
        info["Updates"][0]["CurrentDigest"] = json!(previous);
        assert_eq!(state.resolution(&info, before), None);
    }
}

#[test]
fn pending_image_check_protects_only_the_advertised_target() {
    let mut image = stack_image();
    image.applied.update_available = true;
    let deployment = VerifiedUpdate::DeploymentImage(image.applied.clone());
    assert!(deployment.pending_again(&json!({"LatestImage":"repo@sha256:INDEX"})));
    assert!(!deployment.pending_again(&json!({"LatestImage":"sha256:older"})));

    let stack = VerifiedUpdate::StackImages(vec![image]);
    let mut info = json!({"Updates":[{
        "ServiceName":"web", "ImageName":"nginx:alpine",
        "CurrentDigest":"sha256:old", "LatestDigest":"sha256:index"
    }]});
    assert!(stack.pending_again(&info));
    assert_eq!(stack.resolution(&info, DateTime::<Utc>::MIN_UTC), None);
    info["Updates"][0]["ImageName"] = json!("nginx:stable");
    assert!(!stack.pending_again(&info));
}

#[test]
fn deployment_and_git_resolution_never_accept_unknown_or_different_targets() {
    let now = Utc::now();
    let deployment = |digest: &str| {
        VerifiedUpdate::DeploymentImage(AppliedImage {
            digest: digest.into(),
            remote_digest: Some("sha256:index".into()),
            update_available: false,
        })
    };
    let image = deployment("sha256:abc");
    for digest in ["sha256:abc", "repo@sha256:INDEX"] {
        assert_eq!(
            image.resolution(&json!({"LatestImage":digest}), now),
            Some(UpdateResolution::Applied)
        );
    }
    assert_eq!(
        image.resolution(&json!({"LatestImage":"sha256:newer"}), now),
        None
    );
    assert_eq!(image.resolution(&json!({}), now), None);
    for target in ["", "sha256:index"] {
        assert_eq!(
            deployment("").resolution(&json!({"LatestImage":target}), now),
            None
        );
    }
    let git = VerifiedUpdate::StackGit {
        current: "abc123".into(),
        remote: None,
        checked_at: now,
    };
    assert_eq!(
        git.resolution(&json!({"RemoteCommitSha":"abc123"}), now),
        Some(UpdateResolution::Applied)
    );
    assert_eq!(
        git.resolution(&json!({"RemoteCommitSha":"def456"}), now),
        None
    );
    assert_eq!(
        VerifiedUpdate::StackGit {
            current: String::new(),
            remote: None,
            checked_at: now
        }
        .resolution(&json!({"RemoteCommitSha":""}), now),
        None
    );
    assert!(!is_update_available("StackAutoDeployFailed"));
    assert!(!is_update_available("DeploymentAutoUpdated"));
}

#[test]
fn unavailable_git_source_needs_a_later_clear_observation() {
    let now = Utc::now();
    let before = now - chrono::Duration::seconds(1);
    let unavailable = json!({"RemoteCommitSha":"bbb","GitSourceUnavailable":true});
    let git = |remote: Option<&str>| VerifiedUpdate::StackGit {
        current: "aaa".into(),
        remote: remote.map(String::from),
        checked_at: now,
    };
    assert_eq!(
        git(None).resolution(&unavailable, before),
        Some(UpdateResolution::GitSourceRecovered)
    );
    assert_eq!(git(None).resolution(&unavailable, now), None);
    assert_eq!(
        git(None).resolution(&json!({"RemoteCommitSha":"bbb"}), before),
        None
    );
    for pending in ["bbb", "ccc"] {
        assert_eq!(git(Some(pending)).resolution(&unavailable, before), None);
    }
    assert!(git(Some("BBB")).pending_again(&unavailable));
    assert!(!git(Some("ccc")).pending_again(&unavailable));
}
