# Strip AI Metadata Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An opt-in that removes known AI markers from exported metadata in the CLI and the web app, and keeps everything else.

**Architecture:** A new pass, `strip_ai`, maps one `MetadataBundle` to another. Callers run it between `extract` and `merge`, so `merge` and default output do not change. XMP, IPTC, and EXIF byte edits live next to their existing parsers; `ai.rs` holds the marker rules and the dispatch.

**Tech Stack:** Rust (quick-xml, flate2, already present), clap, wasm-bindgen, ts-rs, React, Zustand, i18next, vitest.

**Spec:** `docs/superpowers/specs/2026-12-24-strip-ai-metadata-design.md`

## Global Constraints

- Off by default. With the option off, output is byte-identical to today's.
- No new dependencies.
- Reports carry field names, never values.
- XMP names match by namespace URI, never by prefix.
- Parsers stay bounded by `MetadataLimits`; malformed input is a reported issue, never a panic.
- `cargo clippy --workspace -- -D warnings` passes after every task.

## Review Focus

- Option on, source has no AI markers: output is byte-identical to option off. (Task 2)
- A1111 parameters in a compressed `zTXt` or compressed `iTXt` chunk: removed. (Task 2)
- The same marker twice in one XMP packet (attribute and element): both removed. (Task 1)
- IPTC block without the Google credit: `photoshop:LegacyIPTCDigest` is kept. (Task 1)
- JPEG source exported as PNG or WebP: XMP markers are gone there too. (Task 2)

---

### Task 1: `strip_ai` for XMP and IPTC

**Files:**
- Create: `crates/r3sizer-metadata/src/ai.rs`, `crates/r3sizer-metadata/tests/ai.rs`
- Modify: `crates/r3sizer-metadata/src/{lib,types,xmp,iptc}.rs`, `crates/r3sizer/src/metadata.rs` (`reason_name`)

**Interfaces:**
- Produces:
  - `pub fn strip_ai(bundle: &MetadataBundle, limits: &MetadataLimits) -> MetadataBundle`, re-exported from `lib.rs`
  - `MetadataIssueReason::RemovedByRequest`, serialized as `removed_by_request`
  - `pub(crate) fn xmp::strip_ai(raw: &[u8], limits: &MetadataLimits, iptc_edited: bool) -> (Option<Vec<u8>>, Vec<MetadataIssue>)`
  - `pub(crate) fn iptc::remove_credit(iim: &[u8], credit: &[u8]) -> Option<Vec<u8>>`; `None` means nothing matched

- [ ] **Step 1: Write failing tests in `tests/ai.rs`**

Copy the small `jpeg`, `jpeg_segment`, `irb`, `iptc_dataset`, and `facts` helpers from `tests/roundtrip.rs` (that directory's convention). Helper `run(source: &[u8]) -> (String, MetadataReport)` does extract, `strip_ai`, then `merge` into `fixtures/plain.jpg`, and returns the lossy text of the output. `packet(attrs, children)` wraps an `rdf:Description` that declares `e` = `http://iptc.org/std/Iptc4xmpExt/2008-02-29/`, `photoshop` = `http://ns.adobe.com/photoshop/1.0/`, `dcterms` = `http://purl.org/dc/terms/`, and `dc`, and always contains `<dc:rights>KEEP</dc:rights>`.

```rust
const CV: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/";

#[test]
fn ai_source_types_are_removed_in_every_xmp_form() {
    for code in ["trainedAlgorithmicMedia", "compositeWithTrainedAlgorithmicMedia", "compositeSynthetic"] {
        for (attrs, children) in [
            (format!(r#"e:DigitalSourceType="{CV}{code}""#), String::new()),
            (String::new(), format!("<e:DigitalSourceType>{CV}{code}</e:DigitalSourceType>")),
            (String::new(), format!(r#"<e:DigitalSourceType rdf:resource="{CV}{code}"/>"#)),
        ] {
            let (out, report) = run(&jpeg_xmp(&packet(&attrs, &children)));
            assert!(!out.contains(code));
            assert!(out.contains("KEEP"));
            assert!(removed(&report, MetadataCategory::Xmp, "DigitalSourceType"));
        }
    }
}

#[test]
fn camera_source_type_and_human_credit_are_kept() {
    let attrs = format!(r#"e:DigitalSourceType="{CV}digitalCapture" photoshop:Credit="Jane Doe" dcterms:provenance="https://example.com/m""#);
    let (out, _) = run(&jpeg_xmp(&packet(&attrs, "")));
    for kept in ["digitalCapture", "Jane Doe", "https://example.com/m"] { assert!(out.contains(kept)); }
}
```

Further tests, same style:
- `ai_fields_credit_and_provenance_are_removed`: the four `AI*` names with value `SECRET`, `photoshop:Credit="Made with Google AI"`, and `dcterms:provenance="self#jumbf=c2pa/x"`. None of the values remain; one `removed_by_request` issue per field name; no issue field contains `SECRET`.
- `duplicate_marker_is_removed_everywhere`: `DigitalSourceType` as attribute and element; the code appears nowhere.
- `google_credit_is_removed_from_iptc_and_digest_goes_with_it`: IIM datasets 2:110 `Made with Google AI` and 2:116 `KEEPIPTC`, plus XMP `photoshop:LegacyIPTCDigest="ABC123"`. Credit and `ABC123` are gone, `KEEPIPTC` stays, issue is `Iptc` / `2:110`.
- `iptc_digest_is_kept_when_iptc_is_untouched`: 2:110 `Jane Doe`; `Jane Doe` and `ABC123` both stay.
- `malformed_xmp_is_dropped_not_leaked`: an unclosed packet with an AI marker; marker absent, a `malformed` issue is present.

In `tests/contract.rs`, extend `metadata_issue_reason_snake_case` with `RemovedByRequest` → `"removed_by_request"`.

- [ ] **Step 2: Run** `cargo test -p r3sizer-metadata --test ai`. Expected: compile error, `strip_ai` not found.

- [ ] **Step 3: Implement**

- `iptc::remove_credit`: walk datasets with the same framing as `validate_iptc_iim`; share one dataset iterator rather than copying the length parsing. Drop every 2:110 whose value equals `credit`.
- `xmp::strip_ai`: call the existing `parse` first and return `(None, vec![issue])` on error, so limits and malformed handling stay identical. Then read the packet with `NsReader`, and drop an attribute, or an element with its whole subtree, when its (namespace, name) and value match the spec table. An element's value is its unescaped text, or its `rdf:resource` attribute. Compare values after trimming; `DigitalSourceType` compares the last `/` segment. Everything else is written back unchanged. If nothing matched, return the input bytes. Drop `LegacyIPTCDigest` only when `iptc_edited`, reported as `RemovedStale`.
- `ai::strip_ai`: process IPTC first, because XMP needs `iptc_edited`; drop an IPTC payload that becomes empty. Copy other payloads, `format`, and `source_color`; append new issues to the existing report.
- `reason_name` in the CLI returns `"removed_by_request"`.
- Update the `classify` doc comment in `xmp.rs`, which says IPTC bytes are never edited.

- [ ] **Step 4: Run** `cargo test -p r3sizer-metadata && cargo clippy --workspace -- -D warnings`. Expected: PASS.

- [ ] **Step 5: Commit** `feat(metadata): strip AI markers from XMP and IPTC`

### Task 2: PNG text, EXIF UserComment, and end-to-end checks

**Files:**
- Modify: `crates/r3sizer-metadata/src/ai.rs`, `src/containers/png.rs`, `src/exif/{mod,patch}.rs`, `tests/ai.rs`

**Interfaces:**
- Consumes: `strip_ai` from Task 1.
- Produces:
  - `pub(crate) fn png::text_entry(kind: &[u8; 4], data: &[u8], max: usize) -> Option<(String, Vec<u8>)>`: keyword and decompressed text
  - `pub(crate) fn exif::remove_user_comment(raw: &[u8], limits: &MetadataLimits, matches: fn(&[u8]) -> bool) -> Result<Option<Vec<u8>>, MetadataIssue>`; `Ok(None)` means nothing matched

- [ ] **Step 1: Write failing tests**

Constant `A1111 = "a cat\nNegative prompt: dog\nSteps: 20, Sampler: Euler a, Seed: 1"`.

- `png_generator_text_is_removed`: `parameters` = `A1111` as `tEXt`, `zTXt`, plain `iTXt`, and compressed `iTXt`; `prompt` and `workflow` = `{"1":{}}`; `Dream`, `sd-metadata`, `invokeai_metadata` = `x`. Each is absent from PNG output and reported as `Text` / keyword.
- `ordinary_png_text_is_kept`: `parameters` = `ISO 100`, `prompt` = `Describe your day`, `Author` = `Jane`. All stay.
- `a1111_user_comment_is_removed`: UserComment (0x9286) in the Exif IFD with prefix `ASCII\0\0\0`, then with `UNICODE\0` in UTF-16 LE and BE. Text is gone, Artist stays, `kamadak-exif` still parses the output, issue is `Exif` / `UserComment`.
- `ordinary_user_comment_is_kept`: `ASCII\0\0\0Family trip` stays.
- `user_comment_aliasing_a_kept_value_drops_exif`: UserComment and Artist share one value range; EXIF is omitted with `malformed` / `aliasing`.
- `source_without_ai_markers_is_byte_identical`: for `fixtures/metadata.{jpg,png,webp}`, `merge` output with and without `strip_ai` is equal.
- `markers_are_gone_across_all_destinations`: JPEG source with the EXIF from `metadata.jpg` and an AI XMP packet, merged into `plain.jpg`, `plain.png`, and `plain.webp`. No `trainedAlgorithmicMedia`; the fixture's Artist and Copyright strings and `KEEP` remain.
- `webp_source_markers_are_removed`: the same packet in a WebP `XMP ` chunk, exported to WebP.

- [ ] **Step 2: Run** `cargo test -p r3sizer-metadata --test ai`. Expected: the generator-text, UserComment-removal, and aliasing tests FAIL.

- [ ] **Step 3: Implement**

- `text_entry`: inflate with the existing `inflate_bounded` and `limits.max_payload_bytes`; return `None` if it cannot be read, and keep such a chunk.
- Signature check: remove NUL bytes from the value, then require both `Steps:` and `Sampler:`. This covers ASCII and either UTF-16 byte order. Add a `ponytail:` comment that non-ASCII text is not decoded because only the two ASCII tokens matter.
- ComfyUI check: trimmed text starts with `{` and ends with `}`. No JSON parser.
- `remove_user_comment`: use `reader::parse`, find 0x9286 in the Exif IFD, and rebuild that IFD with `rebuild_table` at its original span length without the entry. Zero the value range. If that range overlaps the header, any table, or any other entry's value, return the `aliasing` issue; the caller then drops the EXIF payload. A parse error leaves the payload for `exif::correct` to reject as it does today.

- [ ] **Step 4: Run** `cargo test -p r3sizer-metadata && cargo clippy --workspace -- -D warnings`. Expected: PASS.

- [ ] **Step 5: Commit** `feat(metadata): strip AI generation data from PNG text and EXIF`

### Task 3: CLI flag

**Files:**
- Modify: `crates/r3sizer-io/src/lib.rs`, `crates/r3sizer/src/{args,run,sweep,metadata}.rs`, `docs/cli.md`, `CLAUDE.md`
- Test: `crates/r3sizer/tests/metadata_cli.rs`, unit tests in `crates/r3sizer/src/metadata.rs`

**Interfaces:**
- Consumes: `strip_ai`, `RemovedByRequest`.
- Produces: `PipelineArgs::strip_ai_metadata: bool` (`--strip-ai-metadata`); `r3sizer_io::strip_ai` re-export.

- [ ] **Step 1: Write failing tests**

- Unit `requested_removals_are_notes`: a `RemovedByRequest` issue renders exactly `note: /tmp/out.png: metadata xmp/removed_by_request (DigitalSourceType)\n`.
- `process_strips_ai_metadata_only_when_asked`: a PNG with an AI XMP packet. Without the flag the output contains `trainedAlgorithmicMedia`. With it the output does not, stderr contains the `note:` line, stdout does not contain `removed_by_request`, and the exit code is 0.
- `sweep_strips_ai_metadata`: the same source through `sweep --out-dir ... --strip-ai-metadata`; the marker is gone and `summary.json` does not contain `removed_by_request`.

- [ ] **Step 2: Run** `cargo test -p r3sizer`. Expected: FAIL, unexpected argument `--strip-ai-metadata`.

- [ ] **Step 3: Implement**

In both `run.rs` and `sweep.rs`, when the flag is set, replace `loaded.metadata` with `strip_ai(&loaded.metadata, &metadata_limits)` right after loading. `load_with_metadata` and `save_with_metadata` keep their signatures. Flag help: `Remove known AI markers (IPTC/XMP labels, generator prompts) from the output metadata.`

Document the flag, the `note:` line, and the limits (no pixel watermarks, no guarantee about platform labels) in `docs/cli.md`. Add one line on `strip_ai` to the `r3sizer-metadata` section of `CLAUDE.md`.

- [ ] **Step 4: Run** `cargo test --workspace && cargo clippy --workspace -- -D warnings`. Expected: PASS.

- [ ] **Step 5: Commit** `feat(cli): add --strip-ai-metadata`

### Task 4: WASM and web export

**Files:**
- Modify: `crates/r3sizer-metadata/src/types.rs`, `crates/r3sizer-wasm/src/metadata.rs`, `crates/r3sizer-wasm/tests/metadata.rs`
- Regenerate: `web/src/shared/lib/types/generated.ts`
- Modify: `web/src/shared/lib/prefs-storage.ts`, `web/src/entities/export-preferences/model/store.ts`, `web/src/shared/api/processing/metadata.ts`, `web/src/features/export/model/export-image.ts`, `web/src/features/export/ui/{download-button,metadata-message}.tsx`, `web/public/locales/{en,ru}.json`, `docs/testing/metadata-export.md`
- Test: the existing `*.test.ts` beside `metadata.ts`, `export-image.ts`, `download-button.tsx`, `metadata-message.tsx`

**Interfaces:**
- Consumes: `strip_ai`, `RemovedByRequest`.
- Produces:
  - `MetadataExportRequest.strip_ai: bool` with `#[serde(default)]`
  - `preserveEncodedMetadata(source, encoded, facts, stripAi = false)`
  - `ExportSnapshot.stripAi: boolean`
  - store fields `stripAiMetadata: boolean` (default `false`) and `setStripAiMetadata(value: boolean)`, persisted as `stripAiMetadata`

- [ ] **Step 1: Write failing tests**

- `metadata.test.ts`: with `stripAi` true the worker request has `strip_ai: true`; omitted, it has `strip_ai: false`.
- `export-image.test.ts`: `snapshot({ stripAi: true })` passes `true` as the fourth argument of `preserveEncodedMetadata`.
- `metadata-message.test.ts`: add `removed_by_request` to the reasons list. A report with only `removed_by_request` issues does not show `download.metadataPartial`; it shows `download.aiMetadataRemoved` with the field names. A mixed report shows both, and the warning list omits the requested removals.
- `download-button.test.ts`: the checkbox is off by default; ticking it stores the preference, and the next export receives `stripAi: true`.

- [ ] **Step 2: Run** `cd web && npm test`. Expected: the new tests FAIL.

- [ ] **Step 3: Implement**

- `preserve_metadata`: when `request.strip_ai`, pass the extracted bundle through `strip_ai` before `merge`. Set `strip_ai: false` in the existing WASM test's request literal.
- Run `npm run typegen` and commit `generated.ts`.
- Checkbox: a native `<input type="checkbox">` inside a `<label>`, under the button row, visible at every width.
- Requested removals render as one muted `role="status"` line, not in the amber warning.

Copy:

| Key | en | ru |
|---|---|---|
| `download.stripAiMetadata` | Remove AI metadata | Удалить метаданные об ИИ |
| `download.stripAiMetadataHint` | Removes known AI labels and prompts from the file. Does not affect watermarks in the pixels. | Удаляет из файла известные метки ИИ и промпты. Водяные знаки в пикселях остаются. |
| `download.aiMetadataRemoved` | AI metadata removed: {{fields}} | Удалены метаданные об ИИ: {{fields}} |
| `download.metadataReason.removed_by_request` | removed at your request | удалено по вашему запросу |

- [ ] **Step 4: Verify**

Run: `cd web && npm run build && npm test && npm run lint && npm run fsd`, then `cargo test --workspace && cargo clippy --workspace -- -D warnings`. Expected: all pass.

Then run the app and export an AI-marked JPEG with the checkbox off and on. The marker is present in the first file and absent from the second, and the toolbar layout holds at mobile and desktop widths. Add this check to `docs/testing/metadata-export.md`.

- [ ] **Step 5: Commit** `feat(web): add option to remove AI metadata on export`

---

## Before release

Run the CLI with the flag on at least one real photo that a platform wrongly labelled as AI, and check which markers it carried. If the file has a marker outside the spec table, update the spec before extending the code.
