use super::*;
use serde_json::json;

fn member(hash: &str) -> HostInstance {
    serde_json::from_value(json!({
        "service":"web","image":"web:test","image_id":"image","replica":1,
        "started_at":"time","state":"running","config_hash":hash,
        "one_off":false,"security":vec![0;32],"contract":vec![0;32],"mounts":{}
    }))
    .unwrap()
}

#[test]
fn confirmation_needs_a_complete_interval_and_only_the_reviewed_turnover() {
    let capture:Capture=serde_json::from_value(json!({
        "selection":{"rootId":"root","projectDirectory":"photos","projectName":"photos","envMode":"None","composePaths":["compose.yaml"]},
        "tree":"id","mapping":"map","inputs":[],"binds":[],
        "model":{"version":"5.6.1","executable":"pinned","digest":vec![1;32],"cli":"config",
            "services":{"web":{"image":"web:test","replicas":1,"config_hash":"new"}}}
    })).unwrap();
    let mut before: HostProject = serde_json::from_value(json!({
        "name":"photos","boot":Uuid::now_v7(),"resources":vec![0;32],"continuity":vec![0;32],
        "images":{"web":["image",vec![2;32]]},"instances":{"A":member("old")}
    }))
    .unwrap();
    let mut after = before.clone();
    after.instances.clear();
    after.instances.insert("B".into(), member("new"));
    let check = |a: &HostProject, b: &HostProject, changes: &[(&str, &str)]| {
        let events = changes
            .iter()
            .map(|(id, action)| (id.to_string(), action.to_string()))
            .collect::<Vec<_>>();
        settled(
            capture.model.as_ref().unwrap(),
            a,
            b,
            &capture,
            Path::new("/photos"),
            &events,
        )
    };
    let clean = [
        ("B", "create"),
        ("A", "die"),
        ("A", "destroy"),
        ("B", "start"),
    ];
    assert!(check(&before, &after, &clean));
    assert!(check(&after, &after, &[]));
    assert!(!check(&before, &after, &[]));
    for skip in 0..clean.len() {
        let mut partial = clean.to_vec();
        partial.remove(skip);
        assert!(!check(&before, &after, &partial));
    }
    for event in [
        ("B", "start"),
        ("B", "die"),
        ("C", "create"),
        ("A", "destroy"),
        ("B", "restart"),
    ] {
        let mut conflicting = clean.to_vec();
        conflicting.push(event);
        assert!(!check(&before, &after, &conflicting));
    }
    let mut second = after.clone();
    second.instances.clear();
    second.instances.insert("C".into(), member("new"));
    let mut twice = clean.to_vec();
    twice.extend([
        ("B", "die"),
        ("B", "destroy"),
        ("C", "create"),
        ("C", "start"),
    ]);
    assert!(!check(&before, &second, &twice));
    before.instances.insert("A".into(), member("new"));
    assert!(!check(&before, &after, &clean));
    let mut stopped = after.clone();
    stopped.instances.get_mut("B").unwrap().state = "exited".into();
    assert!(!check(&stopped, &after, &[]));
    assert!(check(&stopped, &after, &[("B", "start")]));
    after.boot = Uuid::now_v7();
    assert!(!check(&stopped, &after, &[("B", "start")]));
}
