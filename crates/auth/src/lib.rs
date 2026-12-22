//! Player authentication.
//!
//! - Offline mode: name-based UUID v3 (`OfflinePlayer:<name>`, MD5), the same
//!   scheme vanilla uses when `online-mode=false`.
//! - Online mode: the client encrypts with the server RSA key, and the server
//!   verifies the login with Mojang's `hasJoined` session endpoint.

use aether_protocol::packets::{GameProfile, GameProfileProperty};
use aether_util::Uuid;
use md5::{Digest, Md5};

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("session server request failed: {0}")]
    Http(String),
    #[error("unexpected session server response: {0}")]
    BadResponse(String),
}

/// Computes the offline-mode UUID for a player name.
pub fn offline_uuid(name: &str) -> Uuid {
    let mut hasher = Md5::new();
    hasher.update(b"OfflinePlayer:");
    hasher.update(name.as_bytes());
    let digest: [u8; 16] = hasher.finalize().into();
    Uuid::from_md5(digest)
}

/// Game profile for an offline-mode login.
pub fn offline_profile(name: &str) -> GameProfile {
    GameProfile::new(offline_uuid(name), name)
}

/// Verifies a player login with Mojang's session server.
///
/// `server_hash` is the Minecraft server hash (see
/// [`aether_crypto::minecraft_server_hash`]). Returns `Ok(None)` when the
/// session server rejects the login (HTTP 204).
pub fn has_joined(username: &str, server_hash: &str) -> Result<Option<GameProfile>, AuthError> {
    let url = format!(
        "https://sessionserver.mojang.com/session/minecraft/hasJoined?username={}&serverId={}",
        url_encode(username),
        url_encode(server_hash)
    );
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(8))
        .build();
    let response = match agent.get(&url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(204, _)) | Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => return Err(AuthError::Http(e.to_string())),
    };
    let body = response.into_string().map_err(|e| AuthError::Http(e.to_string()))?;
    parse_has_joined(&body).map(Some)
}

/// Parses the JSON body returned by Mojang's `hasJoined` endpoint.
pub fn parse_has_joined(body: &str) -> Result<GameProfile, AuthError> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|e| AuthError::BadResponse(e.to_string()))?;
    let id = value.get("id").and_then(|v| v.as_str()).ok_or_else(|| AuthError::BadResponse("missing id".into()))?;
    let name = value
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AuthError::BadResponse("missing name".into()))?;
    let uuid = Uuid::parse(id).ok_or_else(|| AuthError::BadResponse(format!("bad uuid {}", id)))?;
    let mut properties = Vec::new();
    if let Some(props) = value.get("properties").and_then(|v| v.as_array()) {
        for prop in props {
            let name = prop.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let value = prop.get("value").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let signature = prop.get("signature").and_then(|v| v.as_str()).map(|s| s.to_string());
            properties.push(GameProfileProperty { name, value, signature });
        }
    }
    Ok(GameProfile { uuid, name: name.to_string(), properties })
}

fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            other => out.push_str(&format!("%{:02X}", other)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_vanilla() {
        // Vanilla 26.3 offline-mode capture: AetherProbe joined with this UUID.
        assert_eq!(
            offline_uuid("AetherProbe").hyphenated(),
            "d598b12d-4dc4-3c8a-9d56-e1322dfd76db"
        );
        assert_eq!(offline_profile("AetherProbe").uuid, offline_uuid("AetherProbe"));
    }

    #[test]
    fn parse_has_joined_payload() {
        let body = r#"{
            "id": "069a79f444e94726a5befca90e38aaf5",
            "name": "Notch",
            "properties": [
                {"name": "textures", "value": "dGV4dHVyZQ==", "signature": "c2ln"},
                {"name": "other", "value": "dmFs"}
            ]
        }"#;
        let profile = parse_has_joined(body).unwrap();
        assert_eq!(profile.name, "Notch");
        assert_eq!(profile.uuid.hyphenated(), "069a79f4-44e9-4726-a5be-fca90e38aaf5");
        assert_eq!(profile.properties.len(), 2);
        assert_eq!(profile.properties[0].signature.as_deref(), Some("c2ln"));
        assert!(profile.properties[1].signature.is_none());
        assert!(parse_has_joined("{}").is_err());
    }

    #[test]
    fn url_encoding() {
        assert_eq!(url_encode("Notch"), "Notch");
        assert_eq!(url_encode("a b-c"), "a%20b-c");
    }
}
