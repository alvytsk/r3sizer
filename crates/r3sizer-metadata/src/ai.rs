//! Opt-in removal of AI markers.
//!
//! [`strip_ai`] is a bundle-to-bundle pass callers run between `extract` and
//! `merge`, so `merge` itself behaves the same with or without it. It only
//! removes markers it recognizes; anything ambiguous is matched by value and
//! kept when it doesn't look machine-generated. C2PA manifests need no
//! handling here: no container scanner ever carries them over.

use crate::bundle::{MetadataBundle, Payload};
use crate::containers::png;
use crate::limits::MetadataLimits;
use crate::types::{MetadataCategory, MetadataIssue, MetadataIssueReason, MetadataReport};
use crate::{exif, iptc, xmp};

/// Credit line Google's image tools write to XMP and IPTC.
pub(crate) const GOOGLE_CREDIT: &str = "Made with Google AI";

fn removed(category: MetadataCategory, field: &str) -> MetadataIssue {
    MetadataIssue {
        category,
        reason: MetadataIssueReason::RemovedByRequest,
        field: Some(field.to_string()),
    }
}

/// Automatic1111/Forge generation parameters.
fn is_a1111(value: &[u8]) -> bool {
    // ponytail: dropping NULs reads UTF-16 of either byte order as ASCII.
    // Non-ASCII text turns to noise, but only these two ASCII tokens matter.
    let ascii: Vec<u8> = value.iter().copied().filter(|&b| b != 0).collect();
    let has = |token: &[u8]| ascii.windows(token.len()).any(|w| w == token);
    has(b"Steps:") && has(b"Sampler:")
}

fn is_generator_text(keyword: &str, text: &[u8]) -> bool {
    match keyword {
        "parameters" => is_a1111(text),
        // ComfyUI stores its node graph as a JSON object under these.
        "prompt" | "workflow" => {
            let text = text.trim_ascii();
            text.starts_with(b"{") && text.ends_with(b"}")
        }
        "Dream" | "sd-metadata" => true, // older InvokeAI
        _ => keyword.starts_with("invokeai_"),
    }
}

/// ImageMagick stores profiles it has no PNG chunk for (XMP included) as
/// `Raw profile type <name>` text: `\n<name>\n<length>\n<hex lines>`.
const RAW_PROFILE: &str = "Raw profile type ";

fn decode_raw_profile(text: &[u8]) -> Option<Vec<u8>> {
    let body = text.splitn(4, |&b| b == b'\n').nth(3)?;
    let digits: Option<Vec<u8>> = body
        .iter()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|&b| char::from(b).to_digit(16).map(|d| d as u8))
        .collect();
    let digits = digits?;
    (digits.len() % 2 == 0).then(|| digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect())
}

/// An uncompressed `tEXt` payload holding `data` as a raw profile.
fn encode_raw_profile(keyword: &str, data: &[u8]) -> Payload {
    let name = &keyword[RAW_PROFILE.len()..];
    let mut text = format!("{keyword}\0\n{name}\n{:8}", data.len());
    for (i, b) in data.iter().enumerate() {
        if i % 36 == 0 {
            text.push('\n');
        }
        text.push_str(&format!("{b:02x}"));
    }
    text.push('\n');
    Payload::PngText {
        kind: *b"tEXt",
        data: text.into_bytes(),
    }
}

/// What to keep of a raw profile chunk: `None` drops it. XMP is edited in
/// place; other profiles are dropped whole when they hold a known marker.
fn strip_raw_profile(
    keyword: &str,
    text: &[u8],
    original: &Payload,
    limits: &MetadataLimits,
    issues: &mut Vec<MetadataIssue>,
) -> Option<Payload> {
    let Some(profile) = decode_raw_profile(text) else {
        return Some(original.clone());
    };
    // The APP1 variant keeps the JPEG segment's namespace prefix.
    let prefix = b"http://ns.adobe.com/xap/1.0/\0";
    let (prefix, body) = match profile.strip_prefix(prefix) {
        Some(body) => (&prefix[..], body),
        None => (&b""[..], &profile[..]),
    };
    if body.trim_ascii_start().starts_with(b"<") {
        let (stripped, mut new_issues) = xmp::strip_ai(body, limits, false);
        let unchanged = new_issues.is_empty();
        issues.append(&mut new_issues);
        return match stripped {
            Some(_) if unchanged => Some(original.clone()),
            Some(xmp) => Some(encode_raw_profile(keyword, &[prefix, &xmp].concat())),
            None => None,
        };
    }
    let credit = GOOGLE_CREDIT.as_bytes();
    if is_a1111(&profile) || profile.windows(credit.len()).any(|w| w == credit) {
        issues.push(removed(MetadataCategory::Text, keyword));
        return None;
    }
    Some(original.clone())
}

/// Remove known AI markers from `bundle`, reporting each removed field as
/// [`MetadataIssueReason::RemovedByRequest`]. Everything else is untouched.
pub fn strip_ai(bundle: &MetadataBundle, limits: &MetadataLimits) -> MetadataBundle {
    let mut issues = bundle.report().issues.clone();

    // XMP carries a digest of the IPTC block, so whether IPTC changes has to
    // be known before XMP is processed.
    let without_credit = |p: &Payload| match p {
        Payload::Iptc(iim) => iptc::remove_credit(iim, GOOGLE_CREDIT.as_bytes()),
        _ => None,
    };
    let iptc_edited = bundle.payloads.iter().any(|p| without_credit(p).is_some());

    let mut payloads = Vec::with_capacity(bundle.payloads.len());
    for payload in &bundle.payloads {
        match payload {
            Payload::Iptc(_) => match without_credit(payload) {
                Some(iim) => {
                    issues.push(removed(MetadataCategory::Iptc, "2:110"));
                    if !iim.is_empty() {
                        payloads.push(Payload::Iptc(iim));
                    }
                }
                None => payloads.push(payload.clone()),
            },
            Payload::Xmp(raw) => {
                let (stripped, mut new_issues) = xmp::strip_ai(raw, limits, iptc_edited);
                issues.append(&mut new_issues);
                payloads.extend(stripped.map(Payload::Xmp));
            }
            Payload::Exif(raw) => match exif::remove_user_comment(raw, limits, is_a1111) {
                Ok(Some(stripped)) => {
                    issues.push(removed(MetadataCategory::Exif, "UserComment"));
                    payloads.push(Payload::Exif(stripped));
                }
                Ok(None) => payloads.push(payload.clone()),
                Err(issue) => issues.push(issue),
            },
            Payload::PngText { kind, data } => {
                match png::text_entry(kind, data, limits.max_payload_bytes) {
                    Some((keyword, text)) if is_generator_text(&keyword, &text) => {
                        issues.push(removed(MetadataCategory::Text, &keyword));
                    }
                    Some((keyword, text)) if keyword.starts_with(RAW_PROFILE) => {
                        payloads.extend(strip_raw_profile(
                            &keyword,
                            &text,
                            payload,
                            limits,
                            &mut issues,
                        ));
                    }
                    _ => payloads.push(payload.clone()),
                }
            }
            Payload::Icc(_)
            | Payload::JpegComment(_)
            | Payload::JfifDensity { .. }
            | Payload::PngDensity { .. } => payloads.push(payload.clone()),
        }
    }

    MetadataBundle::new(
        bundle.format,
        payloads,
        bundle.source_color(),
        MetadataReport { issues },
    )
}
