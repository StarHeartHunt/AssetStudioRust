use assetstudio_core::UnityVersion;
use assetstudio_export::sink::{sanitize_filename_component, sanitize_relative_dir};
use assetstudio_export::{
    AssetGroupOption, AssetListQuery, ExportMode, FilterMode, ImageFormat, StudioSession,
};
use clap::Parser;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(
    name = "assetstudio-cli",
    version,
    about = "AssetStudioRust CLI — Fast Rust Unity Asset Explorer & Exporter (aligned with AssetStudioModCLI)"
)]
struct Args {
    /// Input files or folders (AssetBundles, .assets, .apk/.zip, web files)
    #[arg(required = true)]
    input: Vec<PathBuf>,

    /// Working mode: export | raw | dump | jsondump | info | splitObjects | live2d | extract | xml
    #[arg(short = 'm', long = "mode", default_value = "export")]
    mode: String,

    /// Output folder path
    #[arg(short = 'o', long = "output", default_value = "AssetStudioOutput")]
    output: PathBuf,

    /// Filter by asset types (comma-separated, e.g. tex2d,sprite,audio,mesh,shader,text,font,monobehaviour,material)
    #[arg(short = 't', long = "types")]
    types: Option<String>,

    /// Grouping mode: type | container | containerFull | filename | scene | none
    #[arg(short = 'g', long = "group", default_value = "type")]
    group: String,

    /// Filter assets by name/container substring
    #[arg(long = "filter-by-text")]
    filter_text: Option<String>,

    /// Use regex filter on asset name
    #[arg(long = "filter-with-regex")]
    filter_regex: bool,

    /// Exclude matches instead of including
    #[arg(long = "filter-exclude-mode")]
    filter_exclude: bool,

    /// Image export format: png | jpg | bmp | tga | webp
    #[arg(long = "image-format", default_value = "png")]
    image_format: String,

    /// Specify custom Unity version (e.g. 2022.3.2f1)
    #[arg(long = "unity-version")]
    unity_version: Option<String>,

    /// Managed / DummyDll assembly folder for MonoBehaviour parsing
    #[arg(long = "assembly-folder")]
    assembly_folder: Option<PathBuf>,

    /// Load and display all Unity object types
    #[arg(long = "load-all")]
    load_all: bool,

    /// Overwrite existing files
    #[arg(short = 'r', long = "overwrite-existing")]
    overwrite: bool,

    /// Export FBX in ASCII format instead of Binary
    #[arg(long = "fbx-ascii-format")]
    fbx_ascii: bool,

    /// Export 3D models as glTF binary (.glb) instead of FBX
    #[arg(long = "glb")]
    as_glb: bool,

    /// Keep original sprite rect sizes (default: true; accepts --keep-sprite-size=false)
    #[arg(
        long = "keep-sprite-size",
        default_value_t = true,
        default_missing_value = "true",
        num_args = 0..=1,
        action = clap::ArgAction::Set
    )]
    keep_sprite_size: bool,

    /// Decompress asset bundles to disk cache instead of RAM
    #[arg(long = "decompress-to-disk")]
    decompress_to_disk: bool,
}

fn expand_type_alias(token: &str) -> String {
    let trimmed = token.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "tex2d" | "texture2d" => "Texture2D".into(),
        "tex2darray" | "texture2darray" => "Texture2DArray".into(),
        "sprite" => "Sprite".into(),
        "spriteatlas" => "SpriteAtlas".into(),
        "audio" | "audioclip" => "AudioClip".into(),
        "mesh" => "Mesh".into(),
        "text" | "textasset" => "TextAsset".into(),
        "shader" => "Shader".into(),
        "font" => "Font".into(),
        "video" | "videoclip" => "VideoClip".into(),
        "movie" | "movietexture" => "MovieTexture".into(),
        "mono" | "monobehaviour" => "MonoBehaviour".into(),
        "live2d" | "cubism" | "monobehaviour (live2d model)" => {
            "MonoBehaviour (Live2D Model)".into()
        }
        "animator" => "Animator".into(),
        "anim" | "animationclip" => "AnimationClip".into(),
        "material" => "Material".into(),
        "gameobject" => "GameObject".into(),
        "transform" => "Transform".into(),
        "all" => "All".into(),
        _ => trimmed.to_string(),
    }
}

fn parse_group_option(raw: &str) -> Result<AssetGroupOption, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "type" | "typename" => Ok(AssetGroupOption::TypeName),
        "container" | "containerpath" => Ok(AssetGroupOption::ContainerPath),
        "containerfull" | "containerpathfull" => Ok(AssetGroupOption::ContainerPathFull),
        "filename" | "sourcefilename" => Ok(AssetGroupOption::SourceFileName),
        "scene" | "scenehierarchy" => Ok(AssetGroupOption::SceneHierarchy),
        "none" | "donotgroup" => Ok(AssetGroupOption::DoNotGroup),
        other => Err(format!(
            "Unknown --group '{other}' (expected: type, container, containerFull, filename, scene, none)"
        )),
    }
}

fn parse_image_format(raw: &str) -> Result<ImageFormat, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "png" => Ok(ImageFormat::Png),
        "jpg" | "jpeg" => Ok(ImageFormat::Jpeg),
        "bmp" => Ok(ImageFormat::Bmp),
        "tga" => Ok(ImageFormat::Tga),
        "webp" => Ok(ImageFormat::Webp),
        other => Err(format!(
            "Unknown --image-format '{other}' (expected: png, jpg, bmp, tga, webp)"
        )),
    }
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files_recursive(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn build_unpacked_rel(rel: &Path) -> PathBuf {
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let mut safe_rel = sanitize_relative_dir(&rel_str);
    let file_part = safe_rel
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "archive".to_string());
    if safe_rel.as_os_str().is_empty() {
        PathBuf::from(format!("{file_part}_unpacked"))
    } else {
        safe_rel.set_file_name(format!("{file_part}_unpacked"));
        safe_rel
    }
}

fn main() -> ExitCode {
    run()
}

fn run() -> ExitCode {
    let args = Args::parse();
    let mode_lower = args.mode.trim().to_ascii_lowercase();
    if !matches!(
        mode_lower.as_str(),
        "export"
            | "raw"
            | "dump"
            | "jsondump"
            | "info"
            | "splitobjects"
            | "live2d"
            | "extract"
            | "xml"
    ) {
        eprintln!(
            "Unknown --mode '{}' (expected: export, raw, dump, jsondump, info, splitObjects, live2d, extract, xml)",
            args.mode
        );
        return ExitCode::from(2);
    }

    if args.filter_regex && args.filter_exclude {
        eprintln!("--filter-with-regex and --filter-exclude-mode cannot be combined");
        return ExitCode::from(2);
    }

    // Validate all input paths upfront so missing inputs always fail clearly with exit 2
    for p in &args.input {
        if !p.exists() {
            eprintln!("Input path does not exist: {}", p.display());
            return ExitCode::from(2);
        }
    }

    if let Some(asm_dir) = &args.assembly_folder {
        if !asm_dir.is_dir() {
            eprintln!(
                "--assembly-folder does not exist or is not a directory: {}",
                asm_dir.display()
            );
            return ExitCode::from(2);
        }
    }

    let group_option = match parse_group_option(&args.group) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    let image_format = match parse_image_format(&args.image_format) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    let selected_types: Vec<String> = args
        .types
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(expand_type_alias)
                .collect()
        })
        .unwrap_or_default();

    // Reject unsupported filter/type flag combinations before performing any writes
    if mode_lower == "extract"
        && (!selected_types.is_empty()
            || args.filter_text.is_some()
            || args.filter_regex
            || args.filter_exclude)
    {
        eprintln!(
            "-t/--types, --filter-by-text, --filter-with-regex, and --filter-exclude-mode are not supported with -m extract"
        );
        return ExitCode::from(2);
    }

    if mode_lower == "splitobjects"
        && !selected_types.is_empty()
        && !selected_types
            .iter()
            .all(|t| t.eq_ignore_ascii_case("All") || t.eq_ignore_ascii_case("GameObject"))
    {
        eprintln!(
            "-t/--types ({}) is not supported with -m splitObjects; use --filter-by-text / --filter-with-regex / --filter-exclude-mode to filter scene objects",
            selected_types.join(", ")
        );
        return ExitCode::from(2);
    }

    if mode_lower == "live2d"
        && !selected_types.is_empty()
        && !selected_types.iter().all(|t| {
            t.eq_ignore_ascii_case("All")
                || t.eq_ignore_ascii_case("MonoBehaviour")
                || t.eq_ignore_ascii_case("MonoBehaviour (Live2D Model)")
        })
    {
        eprintln!(
            "-t/--types ({}) is incompatible with -m live2d; use --filter-by-text to filter Live2D models",
            selected_types.join(", ")
        );
        return ExitCode::from(2);
    }

    let mut session = StudioSession::new();
    session.display_all = args.load_all;
    if !args.load_all
        && !selected_types.is_empty()
        && !selected_types.iter().any(|t| t.eq_ignore_ascii_case("All"))
    {
        session.explicit_include_types = selected_types.iter().cloned().collect();
    }
    session.manager.options.decompress_to_disk = args.decompress_to_disk;
    session.export_options.overwrite_existing_files = args.overwrite;
    session.export_options.image_format = image_format;
    session.export_options.keep_sprite_size = args.keep_sprite_size;
    session.export_options.fbx_settings.fbx_format = if args.fbx_ascii { 1 } else { 0 };
    session.export_options.asset_group_option = group_option;

    if let Some(uv) = &args.unity_version {
        match UnityVersion::parse(uv) {
            Ok(v) => session.manager.options.game_specific.custom_unity_version = Some(v),
            Err(e) => {
                eprintln!("Invalid --unity-version: {e}");
                return ExitCode::from(2);
            }
        }
    }
    if let Some(asm_dir) = &args.assembly_folder {
        session
            .assembly_loader
            .set_assembly_dir(Some(asm_dir.clone()));
    }

    if mode_lower == "extract" {
        let mut total_extracted = 0usize;
        let mut total_skipped = 0usize;
        let mut total_failed = 0usize;
        let mut had_error = false;

        for p in &args.input {
            if p.is_dir() {
                let mut files = Vec::new();
                if let Err(e) = collect_files_recursive(p, &mut files) {
                    eprintln!("Failed to read directory {}: {e}", p.display());
                    had_error = true;
                    continue;
                }
                for f in files {
                    let rel = f.strip_prefix(p).unwrap_or(&f);
                    let rel_unpacked = build_unpacked_rel(rel);
                    let dest_display = args.output.join(&rel_unpacked);
                    match session.manager.extract_archive_file_under_root(
                        &f,
                        &args.output,
                        &rel_unpacked,
                        args.overwrite,
                    ) {
                        Ok(s) => {
                            if s.extracted > 0 || s.skipped > 0 || s.failed > 0 {
                                println!(
                                    "Extracted {} file(s) (skipped={}, failed={}) from {} -> {}",
                                    s.extracted,
                                    s.skipped,
                                    s.failed,
                                    f.display(),
                                    dest_display.display()
                                );
                            }
                            for err in &s.errors {
                                eprintln!("  ERR ({}): {err}", f.display());
                            }
                            total_extracted += s.extracted;
                            total_skipped += s.skipped;
                            total_failed += s.failed;
                        }
                        Err(e) => {
                            eprintln!("Extract error on {}: {e}", f.display());
                            had_error = true;
                        }
                    }
                }
            } else {
                let fname = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "archive".to_string());
                let rel_unpacked =
                    PathBuf::from(format!("{}_unpacked", sanitize_filename_component(&fname)));
                let dest_display = args.output.join(&rel_unpacked);
                match session.manager.extract_archive_file_under_root(
                    p,
                    &args.output,
                    &rel_unpacked,
                    args.overwrite,
                ) {
                    Ok(s) => {
                        if s.extracted == 0 && s.skipped == 0 && s.failed == 0 {
                            eprintln!(
                                "Unsupported or empty archive (expected Unity Bundle or WebFile): {}",
                                p.display()
                            );
                            had_error = true;
                        } else {
                            println!(
                                "Extracted {} file(s) (skipped={}, failed={}) from {} -> {}",
                                s.extracted,
                                s.skipped,
                                s.failed,
                                p.display(),
                                dest_display.display()
                            );
                            for err in &s.errors {
                                eprintln!("  ERR ({}): {err}", p.display());
                            }
                            total_extracted += s.extracted;
                            total_skipped += s.skipped;
                            total_failed += s.failed;
                        }
                    }
                    Err(e) => {
                        eprintln!("Extract error on {}: {e}", p.display());
                        had_error = true;
                    }
                }
            }
        }

        println!(
            "Total extracted={}, skipped={}, failed={}",
            total_extracted, total_skipped, total_failed
        );
        if had_error || total_failed > 0 {
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    let overview = match session.load_paths(&args.input) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Load failed: {e}");
            return ExitCode::from(1);
        }
    };

    println!(
        "Loaded {} file(s), {} asset(s) | Product: {} | Unity: {} | Platform: {}",
        overview.file_count,
        overview.asset_count,
        overview.product_name,
        overview.unity_version,
        overview.target_platform
    );

    let filter_mode = if args.filter_regex {
        FilterMode::RegexName
    } else if args.filter_exclude {
        FilterMode::Exclude
    } else {
        FilterMode::Include
    };

    let query = AssetListQuery {
        search_text: args.filter_text.unwrap_or_default(),
        filter_mode,
        selected_types,
        sort_column: None,
        reverse_sort: false,
    };

    let matched_ids = match session.query_assets(&query) {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("Filter error: {e}");
            return ExitCode::from(2);
        }
    };

    match mode_lower.as_str() {
        "info" => {
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for &id in &matched_ids {
                *counts
                    .entry(session.assets[id].type_string.as_str())
                    .or_insert(0) += 1;
            }
            println!("Matched assets: {}", matched_ids.len());
            for (t, c) in counts {
                println!("  {t:<28} {c}");
            }
        }
        "export" | "raw" | "dump" | "jsondump" => {
            let mode = match mode_lower.as_str() {
                "raw" => ExportMode::Raw,
                "dump" => ExportMode::Dump,
                "jsondump" => ExportMode::JsonDump,
                _ => ExportMode::Convert,
            };
            match session.export_by_ids(&matched_ids, &args.output, mode) {
                Ok(s) => {
                    println!(
                        "Done: exported={}, skipped={}, failed={}",
                        s.exported, s.skipped, s.failed
                    );
                    for err in &s.errors {
                        eprintln!("  ERR: {err}");
                    }
                    if s.failed > 0 {
                        return ExitCode::from(1);
                    }
                }
                Err(e) => {
                    eprintln!("Export failed: {e}");
                    return ExitCode::from(1);
                }
            }
        }
        "xml" => {
            if let Err(e) = std::fs::create_dir_all(&args.output) {
                eprintln!(
                    "Failed to create output directory {}: {e}",
                    args.output.display()
                );
                return ExitCode::from(1);
            }
            let xml_path = args.output.join("assets.xml");
            if let Err(e) =
                session.export_xml_by_ids_with_overwrite(&matched_ids, &xml_path, args.overwrite)
            {
                eprintln!("XML export failed: {e}");
                return ExitCode::from(1);
            }
            println!("Exported asset list XML to {}", xml_path.display());
        }
        "splitobjects" => {
            match session.export_filtered_scene_objects_split(&query, &args.output, args.as_glb) {
                Ok(s) => {
                    println!(
                        "Split objects exported={}, skipped={}, failed={}",
                        s.exported, s.skipped, s.failed
                    );
                    for err in &s.errors {
                        eprintln!("  ERR: {err}");
                    }
                    if s.failed > 0 {
                        return ExitCode::from(1);
                    }
                }
                Err(e) => {
                    eprintln!("Model export failed: {e}");
                    return ExitCode::from(1);
                }
            }
        }
        "live2d" => match session.export_filtered_live2d(&query, &args.output) {
            Ok(s) => {
                println!(
                    "Live2D exported={}, skipped={}, failed={}",
                    s.exported, s.skipped, s.failed
                );
                for err in &s.errors {
                    eprintln!("  ERR: {err}");
                }
                if s.failed > 0 {
                    return ExitCode::from(1);
                }
            }
            Err(e) => {
                eprintln!("Live2D export failed: {e}");
                return ExitCode::from(1);
            }
        },
        _ => unreachable!(),
    }

    ExitCode::SUCCESS
}
