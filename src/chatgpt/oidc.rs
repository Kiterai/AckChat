use super::{ISSUER, TIMEOUT, now};
use crate::{App, Error, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde::Deserialize;

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: String,
}

#[derive(Deserialize)]
struct Keys {
    keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Key {
    kid: Option<String>,
    kty: String,
    alg: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    n: Option<String>,
    e: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    Single(String),
    Multiple(Vec<String>),
}

#[derive(Deserialize)]
pub struct Identity {
    iss: String,
    aud: Audience,
    exp: u64,
    iat: u64,
    nbf: Option<u64>,
    azp: Option<String>,
    nonce: String,
    pub sub: String,
    pub email: Option<String>,
}

impl Identity {
    fn valid(&self, client: &str, nonce: &str, now: u64) -> bool {
        // Only the issued client is trusted as an audience for this public client.
        let audience_matches = match &self.aud {
            Audience::Single(aud) => aud == client,
            Audience::Multiple(aud) => aud.len() == 1 && aud[0] == client,
        };
        let latest = now.saturating_add(5);
        self.iss == ISSUER
            && audience_matches
            && self.azp.as_deref().is_none_or(|azp| azp == client)
            && self.exp > now
            && self.iat <= latest
            && self.nbf.is_none_or(|nbf| nbf <= latest)
            && self.nonce == nonce
            && !self.sub.trim().is_empty()
            && !self.sub.contains('\0')
            && self
                .email
                .as_deref()
                .is_none_or(|email| !email.contains('\0'))
    }
}

fn decode(segment: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(segment).ok()
}

fn token_header(signed: &str) -> Option<Header> {
    let (header, _) = signed.split_once('.')?;
    let header: Header = serde_json::from_slice(&decode(header)?).ok()?;
    (header.alg == "RS256" && !header.kid.is_empty()).then_some(header)
}

fn signed_identity(signed: &str, signature: &str, header: &Header, keys: Keys) -> Option<Identity> {
    let mut matching = keys
        .keys
        .into_iter()
        .filter(|key| key.kid.as_deref() == Some(&header.kid));
    let key = matching.next()?;
    if matching.next().is_some()
        || key.kty != "RSA"
        || key.alg.as_deref().is_some_and(|alg| alg != "RS256")
        || key.usage.as_deref().is_some_and(|usage| usage != "sig")
    {
        return None;
    }
    let key = RsaPublicKeyComponents {
        n: decode(key.n.as_deref()?)?,
        e: decode(key.e.as_deref()?)?,
    };
    key.verify(
        &RSA_PKCS1_2048_8192_SHA256,
        signed.as_bytes(),
        &decode(signature)?,
    )
    .ok()?;
    let (_, claims) = signed.split_once('.')?;
    serde_json::from_slice(&decode(claims)?).ok()
}

pub async fn verify(app: &App, token: &str, client: &str, nonce: &str) -> Result<Identity> {
    let invalid = || Error::bad("ChatGPT の ID トークンを検証できません");
    let (signed, signature) = token.rsplit_once('.').ok_or_else(invalid)?;
    let header = token_header(signed).ok_or_else(invalid)?;
    let response = app
        .http
        .get(format!("{ISSUER}/.well-known/jwks.json"))
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|_| super::provider_error())?
        .error_for_status()
        .map_err(|_| super::provider_error())?;
    let keys = response.json().await.map_err(|_| super::provider_error())?;
    signed_identity(signed, signature, &header, keys)
        .filter(|identity| identity.valid(client, nonce, now()))
        .ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requires_the_pending_client_nonce_and_a_current_identity() {
        let mut claims = json!({
            "iss": ISSUER, "aud": ["oaiapp_test"], "exp": 101, "iat": 99,
            "nonce": "pending", "sub": "account",
        });
        let valid = |claims| {
            serde_json::from_value::<Identity>(claims)
                .unwrap()
                .valid("oaiapp_test", "pending", 100)
        };
        assert!(valid(claims.clone()));
        for (claim, value) in [
            ("iss", json!("https://other.example")),
            ("aud", json!(["oaiapp_test", "untrusted"])),
            ("aud", json!("dynamic_agent_client")),
            ("exp", json!(100)),
            ("nonce", json!("another")),
            ("sub", json!("")),
        ] {
            let mut rejected = claims.clone();
            rejected[claim] = value;
            assert!(!valid(rejected), "{claim}");
        }
        claims["azp"] = json!("different_client");
        assert!(!valid(claims));
    }

    #[test]
    fn rejects_unsigned_and_wrongly_signed_tokens() {
        let header = |alg| {
            let encoded = URL_SAFE_NO_PAD.encode(json!({"alg": alg, "kid": "test"}).to_string());
            format!("{encoded}.e30")
        };
        assert!(token_header(&header("none")).is_none());
        let signed = header("RS256");
        let selected = token_header(&signed).unwrap();
        let keys = serde_json::from_value(json!({
            "keys": [{"kty": "RSA", "kid": "test", "n": "AQ", "e": "AQAB"}],
        }))
        .unwrap();
        assert!(signed_identity(&signed, "AA", &selected, keys).is_none());
    }
}
