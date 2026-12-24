# Strip AI metadata: design

Status: approved 2026-12-24

## Intent

Photos that were only lightly edited are sometimes shown as AI content because
an editor left AI markers in their metadata. Add an opt-in that removes those
markers on export and leaves all other metadata alone.

## Goals

- One option, off by default, in CLI `process`, CLI `sweep`, and the web export.
- Remove known AI markers from XMP, IPTC, PNG text, and EXIF UserComment.
- Keep authorship, keywords, camera, date, and GPS.
- Report every removed field by name, never by value.

## Non-goals

- Pixel watermarks (SynthID and similar). The option makes no promise that a
  platform will not label the image.
- C2PA manifests: already never copied to the output, with or without the option.
- Edit history (`xmpMM:History`), EXIF `Software` / `ImageDescription`, JPEG
  comments, XMP inside EXIF tag 0x02BC, and PNG text keys not listed below. Extend the list when a real
  file shows a need.

## Approaches considered

- **A. Only the "edited with AI" label.** Smallest, and keeps the label on fully
  generated images, but leaves the Google credit and prompts behind.
- **B. All known AI markers (chosen).** Covers more tools. Costs IPTC editing
  and prompt heuristics, and also removes labels from fully generated images.
- **C. Drop the whole XMP block.** Simplest, but loses copyright and keywords.

## What is removed

| Location | Removed when |
|---|---|
| `Iptc4xmpExt:DigitalSourceType` | value ends in `trainedAlgorithmicMedia`, `compositeWithTrainedAlgorithmicMedia`, or `compositeSynthetic`; other values stay |
| `Iptc4xmpExt:AISystemUsed`, `AISystemVersionUsed`, `AIPromptInformation`, `AIPromptWriterName` | always |
| `photoshop:Credit`, IPTC 2:110 | value is exactly `Made with Google AI` |
| `dcterms:provenance` | value starts with `self#jumbf` |
| `photoshop:LegacyIPTCDigest` | IPTC bytes were edited, so the digest is stale |
| PNG text `parameters` | value has the A1111 signature (`Steps:` and `Sampler:`) |
| PNG text `prompt`, `workflow` | value is a JSON object (ComfyUI) |
| PNG text `Dream`, `sd-metadata`, `invokeai_*` | always (InvokeAI) |
| PNG text `Raw profile type *` (ImageMagick) | XMP is edited by the XMP rules above; other profiles are dropped when they hold the Google credit or the A1111 signature |
| EXIF UserComment | A1111 signature, in ASCII or UTF-16 |

XMP names match by namespace URI. Values are read from all three forms:
attribute, element text, and `rdf:resource`. XMP that cannot be parsed is
already dropped whole today, so it cannot leak a marker.

## How it works

- `r3sizer-metadata` gains a separate pass over `MetadataBundle`, run between
  `extract` and `merge`. The `merge` signature and default behaviour do not change.
- New `MetadataIssueReason::RemovedByRequest`.
- CLI: `--strip-ai-metadata` in the shared `PipelineArgs`. Removed fields print
  to stderr as `note:`, not `warning:`. JSON output is unchanged.
- WASM: `strip_ai` on `MetadataExportRequest`, defaulting to `false`.
  `generated.ts` is regenerated.
- Web: a switch in an Export section of the parameter panel. The export message
  floats over the image and can be dismissed. Requested removals do not trigger the
  metadata-loss warning. If metadata processing fails, the existing fallback
  exports the encoded image with no source metadata.
- No new dependencies.

## Tests

- Each table row: removed when it matches, kept when it does not
  (`digitalCapture`, a human credit, an ordinary `prompt` text).
- Option off: output is byte-identical to today's.
- End to end for JPEG, PNG, and WebP: markers gone, copyright and camera kept.

## To verify during the build

The marker values come from third-party tools and synthetic files. Before
release, check at least one real photo that was wrongly labelled as AI.
