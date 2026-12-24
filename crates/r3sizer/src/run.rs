/// Core run logic: load → process → save → print summary.
use anyhow::{bail, Context, Result};

use r3sizer_core::{AutoSharpParams, ClampPolicy, FitStrategy, MetricWeights, ProbeConfig};
use r3sizer_io::{load_with_metadata, save_with_metadata, strip_ai, DecodeLimits, MetadataLimits};

use crate::{
    args::{OutputFormat, PipelineArgs, ProcessArgs},
    metadata::write_metadata_warnings,
    output::{print_summary, print_summary_json},
};

/// Resolve target dimensions from pipeline args and input image size.
pub fn resolve_dimensions(args: &PipelineArgs, src_w: u32, src_h: u32) -> Result<(u32, u32)> {
    match (args.width, args.height, args.preserve_aspect_ratio) {
        (Some(w), Some(h), _) => Ok((w, h)),
        (Some(w), None, true) => {
            let h = ((w as f64 / src_w as f64) * src_h as f64).round() as u32;
            Ok((w, h.max(1)))
        }
        (None, Some(h), true) => {
            let w = ((h as f64 / src_h as f64) * src_w as f64).round() as u32;
            Ok((w.max(1), h))
        }
        (None, None, _) => bail!("at least one of --width or --height is required"),
        (_, None, false) | (None, _, false) => {
            bail!("both --width and --height are required unless --preserve-aspect-ratio is set")
        }
    }
}

/// Build pipeline params from pipeline args + resolved dimensions.
pub fn build_params(args: &PipelineArgs, target_width: u32, target_height: u32) -> AutoSharpParams {
    let pipeline_mode = args.mode.map(r3sizer_core::PipelineMode::from);

    if let Some(ref name) = args.preset {
        match crate::presets::preset_params(name, target_width, target_height) {
            Ok(mut params) => {
                params.pipeline_mode = pipeline_mode;
                return params.resolved();
            }
            Err(e) => {
                eprintln!("Warning: {e}; falling back to manual configuration");
            }
        }
    }

    let probe_strengths = if let Some(ref strengths) = args.probe_strengths {
        ProbeConfig::Explicit(strengths.clone())
    } else {
        AutoSharpParams::default().probe_strengths
    };

    let metric_weights = if let Some(ref w) = args.metric_weights {
        if w.len() == 4 {
            MetricWeights {
                gamut_excursion: w[0],
                halo_ringing: w[1],
                edge_overshoot: w[2],
                texture_flattening: w[3],
            }
        } else {
            eprintln!("Warning: --metric-weights requires exactly 4 values, using defaults");
            MetricWeights::default()
        }
    } else {
        MetricWeights::default()
    };

    let params = AutoSharpParams {
        target_width,
        target_height,
        probe_strengths,
        target_artifact_ratio: args.target_artifact_ratio,
        enable_contrast_leveling: args.enable_contrast_leveling,
        sharpen_sigma: args.sharpen_sigma,
        fit_strategy: FitStrategy::Cubic,
        output_clamp: ClampPolicy::Clamp,
        sharpen_mode: args.sharpen_mode.into(),
        metric_mode: args.metric_mode.into(),
        artifact_metric: args.artifact_metric.into(),
        metric_weights,
        diagnostics_level: args.diagnostics_level.into(),
        selection_policy: args.selection_policy.into(),
        pipeline_mode,
        ..Default::default()
    };
    params.resolved()
}

pub fn run(args: &ProcessArgs) -> Result<()> {
    // --- Load ---
    let limits = DecodeLimits {
        max_pixels: args.pipeline.max_pixels,
        max_dimension: args.pipeline.max_dimension,
    };
    let metadata_limits = MetadataLimits::default();
    let mut loaded = load_with_metadata(&args.input, &limits, &metadata_limits)
        .with_context(|| format!("failed to load input file: {}", args.input.display()))?;
    if args.pipeline.strip_ai_metadata {
        loaded.metadata = strip_ai(&loaded.metadata, &metadata_limits);
    }

    // --- Resolve target dimensions ---
    let (target_width, target_height) =
        resolve_dimensions(&args.pipeline, loaded.image.width(), loaded.image.height())?;

    // --- Build params ---
    let params = build_params(&args.pipeline, target_width, target_height);

    // --- Process ---
    let output = r3sizer_core::process_auto_sharp_downscale(&loaded.image, &params)
        .context("pipeline processing failed")?;

    // --- Save image (merging source metadata) ---
    let report = save_with_metadata(&output.image, &args.output, &loaded, &metadata_limits)
        .with_context(|| format!("failed to save output file: {}", args.output.display()))?;
    write_metadata_warnings(&mut std::io::stderr().lock(), &args.output, &report)?;

    // --- Print summary ---
    match args.output_format {
        OutputFormat::Text => print_summary(&output.diagnostics),
        OutputFormat::Json => print_summary_json(&output.diagnostics)?,
    }

    // --- Optionally write diagnostics JSON ---
    if let Some(ref diag_path) = args.diagnostics {
        let json = serde_json::to_string_pretty(&output.diagnostics)
            .context("failed to serialise diagnostics")?;
        std::fs::write(diag_path, json)
            .with_context(|| format!("failed to write diagnostics to {}", diag_path.display()))?;
        if matches!(args.output_format, OutputFormat::Text) {
            println!("Diagnostics written to     : {}", diag_path.display());
        }
    }

    Ok(())
}
