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
        "Dream" | "sd-metadata" | "invokeai_metadata" => true, // InvokeAI
        _ => false,
    }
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
