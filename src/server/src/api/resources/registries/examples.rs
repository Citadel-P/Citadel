use serde_json::{Value, json};
pub(crate) fn dockerhub() -> Value {
    json!({"name":"publisher","status":"Active","configuration":{"$type":"DockerHub","nameSpace":"example"},"authentication":{"kind":"Credential","credentialId":"10000000-0000-0000-0000-000000000001"}})
}
pub(crate) fn github() -> Value {
    json!({"name":"packages","status":"Active","configuration":{"$type":"GitHub","nameSpace":"example","ownerKind":"Organization"},"authentication":{"kind":"Anonymous"}})
}
pub(crate) fn custom() -> Value {
    json!({"name":"local","registryHost":"registry.example:5000","status":"Active","configuration":{"$type":"Custom"},"authentication":{"kind":"Anonymous"}})
}
