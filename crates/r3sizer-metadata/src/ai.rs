//! Opt-in removal of AI markers.
//!
//! [`strip_ai`] is a bundle-to-bundle pass callers run between `extract` and
//! `merge`, so `merge` itself behaves the same with or without it. It only
//! removes markers it recognizes; anything ambiguous is matched by value and
//! kept when it doesn't look machine-generated. C2PA manifests need no
//! handling here: no container scanner ever carries them over.

use crate::bundle::{MetadataBundle, Payload};
use crate::limits::MetadataLimits;
use crate::types::{MetadataCategory, MetadataIssue, MetadataIssueReason, MetadataReport};
use crate::{iptc, xmp};

/// Credit line Google's image tools write to XMP and IPTC.
pub(crate) const GOOGLE_CREDIT: &str = "Made with Google AI";

fn removed(category: MetadataCategory, field: &str) -> MetadataIssue {
    MetadataIssue {
        category,
        reason: MetadataIssueReason::RemovedByRequest,
        field: Some(field.to_string()),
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
            other => payloads.push(other.clone()),
        }
    }

    MetadataBundle::new(
        bundle.format,
        payloads,
        bundle.source_color(),
        MetadataReport { issues },
    )
}
