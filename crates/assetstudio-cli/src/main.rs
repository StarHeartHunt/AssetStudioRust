use assetstudio_core::UnityVersion;
use assetstudio_export::{
    AssetGroupOption, AssetListQuery, ExportMode, FilterMode, ImageFormat, StudioSession,
};
use clap::Parser;
use std::collections::BTreeMap;
use std::path::PathBuf;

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

    /// Filter by asset types (comma-separated, e.g. tex2d,sprite,audio,mesh,shader,text,font,monobehaviour)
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

    /// Keep original sprite rect sizes (default: true)
    #[arg(long = "keep-sprite-size", default_value_t = true)]
    keep_sprite_size: bool,

    /// Decompress asset bundles to disk cache instead of RAM
    #[arg(long = "decompress-to-disk")]
    decompress_to_disk: bool,
}

fn expand_type_alias(token: &str) -> String {
    match token.trim().to_ascii_lowercase().as_str() {
        "tex2d" | "texture2d" => "Texture2D".into(),
        "tex2darray" | "texture2darray" => "Texture2DArray".into(),
        "sprite" => "Sprite".into(),
        "audio" | "audioclip" => "AudioClip".into(),
        "mesh" => "Mesh".into(),
        "text" | "textasset" => "TextAsset".into(),
        "shader" => "Shader".into(),
        "font" => "Font".into(),
        "video" | "videoclip" => "VideoClip".into(),
        "movie" | "movietexture" => "MovieTexture".into(),
        "mono" | "monobehaviour" => "MonoBehaviour".into(),
        "animator" => "Animator".into(),
        "anim" | "animationclip" => "AnimationClip".into(),
        "material" => "Material".into(),
        other => other.to_string(),
    }
}

fn main() {
    let args = Args::parse();
    let mut session = StudioSession::new();
    session.display_all = args.load_all;
    session.manager.options.decompress_to_disk = args.decompress_to_disk;
    session.export_options.overwrite_existing_files = args.overwrite;
    session.export_options.image_format = ImageFormat::from_str_loose(&args.image_format);
    session.export_options.keep_sprite_size = args.keep_sprite_size;
    session.export_options.fbx_settings.fbx_format = if args.fbx_ascii { 1 } else { 0 };
    session.export_options.asset_group_option = match args.group.to_ascii_lowercase().as_str() {
        "container" => AssetGroupOption::ContainerPath,
        "containerfull" => AssetGroupOption::ContainerPathFull,
        "filename" => AssetGroupOption::SourceFileName,
        "scene" => AssetGroupOption::SceneHierarchy,
        "none" => AssetGroupOption::DoNotGroup,
        _ => AssetGroupOption::TypeName,
    };

    if let Some(uv) = &args.unity_version {
        match UnityVersion::parse(uv) {
            Ok(v) => session.manager.options.game_specific.custom_unity_version = Some(v),
            Err(e) => {
                eprintln!("Invalid --unity-version: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(asm_dir) = &args.assembly_folder {
        session.assembly_loader.set_assembly_dir(Some(asm_dir.clone()));
    }

    if args.mode.eq_ignore_ascii_case("extract") {
        let mut total = 0usize;
        for p in &args.input {
            let sub = args.output.join(format!(
                "{}_unpacked",
                p.file_name().unwrap_or_default().to_string_lossy()
            ));
            match session.manager.extract_archive_file(p, &sub) {
                Ok(n) => {
                    println!("Extracted {n} file(s) from {} -> {}", p.display(), sub.display());
                    total += n;
                }
                Err(e) => eprintln!("Extract error on {}: {e}", p.display()),
            }
        }
        println!("Total extracted files: {total}");
        return;
    }

    let overview = match session.load_paths(&args.input) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Load failed: {e}");
            std::process::exit(1);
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

    let selected_types: Vec<String> = args
        .types
        .as_deref()
        .map(|s| s.split(',').map(expand_type_alias).collect())
        .unwrap_or_default();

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
            std::process::exit(1);
        }
    };

    match args.mode.to_ascii_lowercase().as_str() {
        "info" => {
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for &id in &matched_ids {
                *counts.entry(session.assets[id].type_string.as_str()).or_insert(0) += 1;
            }
            println!("Matched assets: {}", matched_ids.len());
            for (t, c) in counts {
                println!("  {t:<28} {c}");
            }
        }
        "export" | "raw" | "dump" | "jsondump" => {
            let mode = match args.mode.to_ascii_lowercase().as_str() {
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
                }
                Err(e) => {
                    eprintln!("Export failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "xml" => {
            let xml_path = args.output.join("assets.xml");
            if let Err(e) = session.export_xml_by_ids(&matched_ids, &xml_path) {
                eprintln!("XML export failed: {e}");
                std::process::exit(1);
            }
            println!("Exported asset list XML to {}", xml_path.display());
        }
        "splitobjects" => {
            match session.export_all_scene_objects_split(&args.output, args.as_glb) {
                Ok(s) => println!(
                    "Split objects exported={}, skipped={}, failed={}",
                    s.exported, s.skipped, s.failed
                ),
                Err(e) => {
                    eprintln!("Model export failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "live2d" => match session.export_live2d(None, None, &args.output) {
            Ok(s) => println!(
                "Live2D exported={}, failed={}",
                s.exported, s.failed
            ),
            Err(e) => {
                eprintln!("Live2D export failed: {e}");
                std::process::exit(1);
            }
        },
        other => {
            eprintln!("Unknown mode: {other}");
            std::process::exit(1);
        }
    }
}
