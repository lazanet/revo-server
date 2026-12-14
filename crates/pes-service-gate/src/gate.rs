//! The HTTP gate used by PES 2013 and, on present evidence, the 2020 generation.
//!
//! By PES 2013 both jobs this crate does had moved off the binary protocol and
//! onto HTTP. The captured session in `corpus/pes2013/` shows a client doing:
//!
//! ```text
//! POST /ntl/api/GateInfo.php          Host: ntl.konamionline.com
//!      req=<hex of a JSON object>     User-Agent: NTL HttpModule/0.1
//!
//! GET  /ME287-E1/info/info_en.txt     Host: info.service.konamionline.com
//!                                     User-Agent: WinningEleven/12.0
//! ```
//!
//! Those are the same two jobs as `0x2005` and `0x2008`: where are the servers,
//! and what is the message of the day. Same roles, different transport.
//!
//! # Why this module exists now
//!
//! The PES 2019 and 2020 executables carry `ntl.service.konami.net`,
//! `ntleu.service.konami.net` and `info.service.konami.net` (READ, their GateInfo
//! URL lists), which are these two names under the newer domain. So the 2020 generation is very likely still on
//! this shape rather than back on the binary service. That makes
//! [`crate::config`] the reusable part across all three generations and the
//! encoding the part that varies, which is why the config types live apart from
//! [`crate::binary`].
//!
//! # What is not here
//!
//! **The response format.** The capture never contains one: the server answered
//! the plaintext request with a `301` to HTTPS, the client reconnected over TLS,
//! and then closed without sending the request again. So we have the question and
//! not the answer.
//!
//! This module therefore parses and records requests and refuses to invent
//! replies. That is the seam rather than the omission: a deployment can log what
//! real clients ask for, which is exactly what is needed to work the response out.

use crate::config::NewsConfig;

/// A `GateInfo.php` request.
///
/// Fields are those observed in the capture. `extra` was empty there and its
/// purpose is unknown, so it is carried rather than interpreted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateInfoRequest {
    /// `PES2013` in the capture. Presumably the discriminator that lets one
    /// endpoint serve several titles.
    pub title_code: String,
    /// `EU` in the capture.
    pub locale: String,
    /// `1.04` in the capture. A game build, not a protocol version.
    pub version: String,
    pub extra: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GateError {
    #[error("no `req` field in the form body")]
    MissingReq,
    #[error("`req` is not valid hex at byte {0}")]
    NotHex(usize),
    #[error("decoded `req` is not valid JSON: {0}")]
    NotJson(String),
    #[error("decoded `req` is missing the {0} field")]
    MissingField(&'static str),
}

impl GateInfoRequest {
    /// Parse an `application/x-www-form-urlencoded` body.
    ///
    /// The single field is `req`, holding an ASCII-hex encoding of a JSON object.
    /// Hex rather than base64 or raw, for no reason anyone has recorded.
    pub fn parse_form(body: &str) -> Result<Self, GateError> {
        let hex = body
            .split('&')
            .find_map(|pair| pair.strip_prefix("req="))
            .ok_or(GateError::MissingReq)?;
        Self::parse_hex(hex)
    }

    /// Parse the hex payload of the `req` field.
    pub fn parse_hex(hex: &str) -> Result<Self, GateError> {
        let bytes = decode_hex(hex)?;
        let json: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| GateError::NotJson(e.to_string()))?;

        let field = |name: &'static str| -> Result<String, GateError> {
            json.get(name)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .ok_or(GateError::MissingField(name))
        };

        Ok(Self {
            title_code: field("titleCode")?,
            locale: field("locale")?,
            version: field("version")?,
            // Empty in the only capture we have, so a missing one is tolerated
            // rather than treated as malformed.
            extra: json
                .get("extra")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        })
    }
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, GateError> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err(GateError::NotHex(bytes.len() - 1));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char)
            .to_digit(16)
            .ok_or(GateError::NotHex(i))?;
        let lo = (bytes[i + 1] as char)
            .to_digit(16)
            .ok_or(GateError::NotHex(i + 1))?;
        out.push((hi * 16 + lo) as u8);
    }
    Ok(out)
}

/// What a gate would answer with, once the response format is known.
///
/// Not implemented for PES 2013. The captured session never contains a gate
/// response, so any body here would be invented, and an invented body is worse
/// than none: it would let a client get further and then fail somewhere with no
/// connection to the cause.
///
/// The seam is that a deployment can serve this endpoint, parse the request, log
/// it and return an explicit failure. That produces the one thing needed to
/// finish the job, which is a real client's request in hand and a place to put
/// the reply once someone captures one.
pub fn respond(request: &GateInfoRequest, config: &NewsConfig) -> Result<Vec<u8>, Unresolved> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    respond_at(request, config, now)
}

/// [`respond`] at a given time, in Unix seconds.
///
/// PES 2017 to PES 2021 (`titleCode` `PES2017` to `PES2021`, which is also what
/// FL27 is taken to send, since it is built on PES 2021) get the smallest reply
/// the client accepts: plain text lines `KEY: value`, where a line starting with
/// `#` is a comment and a value runs to the end of the line. READ from the FL27
/// client's parser: it reads `STATUS`, `API_STATUS`, `LOG_ACTIVE`, `SERVER_TIME`
/// as decimal numbers and `PUT_LOG_URL` as text; `STATUS` must be 200 or the
/// client records a failure, and a zero `API_STATUS` or `LOG_ACTIVE` turns the
/// log upload off, so no `PUT_LOG_URL` is needed. That reading is of FL27
/// only; for PES 2017 to PES 2020 the same reply is INFERRED to be accepted,
/// since those clients share Konami's network library.
///
/// Every other title stays unanswered, as above.
pub fn respond_at(
    request: &GateInfoRequest,
    _config: &NewsConfig,
    now: u64,
) -> Result<Vec<u8>, Unresolved> {
    let code = request.title_code.to_ascii_lowercase();
    if matches!(
        code.as_str(),
        "pes2017" | "pes2018" | "pes2019" | "pes2020" | "pes2021"
    ) {
        return Ok(
            format!("STATUS: 200\nAPI_STATUS: 0\nLOG_ACTIVE: 0\nSERVER_TIME: {now}\n").into_bytes(),
        );
    }
    Err(Unresolved)
}

/// The gate response format is not known. See [`respond`].
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the PES 2013 gate response format is not known; see corpus/pes2013/README.md")]
pub struct Unresolved;

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact `req` value from `corpus/pes2013/pes2013.pcap`.
    const CAPTURED: &str = "7b227469746c65436f6465223a2250455332303133222c226c6f63616c65\
223a224555222c2276657273696f6e223a22312e3034222c226578747261223a22227d";

    #[test]
    fn the_captured_request_parses() {
        let r = GateInfoRequest::parse_hex(CAPTURED).expect("real traffic must parse");
        assert_eq!(r.title_code, "PES2013");
        assert_eq!(r.locale, "EU");
        assert_eq!(r.version, "1.04");
        assert_eq!(r.extra, "");
    }

    #[test]
    fn the_form_wrapper_parses_too() {
        let body = format!("req={CAPTURED}");
        assert_eq!(
            GateInfoRequest::parse_form(&body).unwrap().title_code,
            "PES2013",
        );
    }

    #[test]
    fn the_title_code_is_the_discriminator() {
        // One endpoint, several titles. This is what a polyglot deployment keys
        // on for this generation, in place of the port it keys on for PES6.
        let json = br#"{"titleCode":"PES2014","locale":"JP","version":"2.00","extra":"x"}"#;
        let hex: String = json.iter().map(|b| format!("{b:02x}")).collect();
        let r = GateInfoRequest::parse_hex(&hex).unwrap();
        assert_eq!(r.title_code, "PES2014");
        assert_eq!(r.extra, "x", "extra is carried, not interpreted");
    }

    #[test]
    fn a_missing_req_field_is_named_rather_than_guessed() {
        assert_eq!(
            GateInfoRequest::parse_form("other=1"),
            Err(GateError::MissingReq)
        );
    }

    #[test]
    fn bad_hex_reports_where() {
        assert_eq!(
            GateInfoRequest::parse_hex("7b7g"),
            Err(GateError::NotHex(3))
        );
        assert_eq!(GateInfoRequest::parse_hex("7b7"), Err(GateError::NotHex(2)));
    }

    #[test]
    fn a_missing_json_field_names_itself() {
        let json = br#"{"locale":"EU","version":"1.0"}"#;
        let hex: String = json.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            GateInfoRequest::parse_hex(&hex),
            Err(GateError::MissingField("titleCode")),
        );
    }

    #[test]
    fn responding_is_refused_rather_than_invented() {
        // The point of this test is to fail the day someone implements a guess.
        // The capture contains no gate response, so a body here would be fiction,
        // and fiction lets a client get further and then break somewhere with no
        // connection to the cause.
        let r = GateInfoRequest::parse_hex(CAPTURED).unwrap();
        assert_eq!(respond(&r, &NewsConfig::new()), Err(Unresolved));
    }

    fn request_for(code: &str) -> GateInfoRequest {
        GateInfoRequest {
            title_code: code.into(),
            locale: "US".into(),
            version: "1".into(),
            extra: String::new(),
        }
    }

    #[test]
    fn the_steam_generation_gets_the_minimal_text_reply() {
        for code in [
            "PES2017", "PES2018", "PES2019", "PES2020", "PES2021", "pes2021",
        ] {
            let body = respond_at(&request_for(code), &NewsConfig::new(), 1_795_000_000).unwrap();
            assert_eq!(
                String::from_utf8(body).unwrap(),
                "STATUS: 200\nAPI_STATUS: 0\nLOG_ACTIVE: 0\nSERVER_TIME: 1795000000\n",
                "{code}"
            );
        }
    }

    #[test]
    fn other_titles_stay_unanswered() {
        for code in ["PES2013", "PES2014", "PES2015", "PES2016", "FL27", ""] {
            assert_eq!(
                respond_at(&request_for(code), &NewsConfig::new(), 1),
                Err(Unresolved),
                "{code}"
            );
        }
    }
}
