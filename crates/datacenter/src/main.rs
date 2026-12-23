// SPDX-License-Identifier: AGPL-3.0-only
use std::{
    collections::BTreeSet, env, ffi::OsString, fs, io, num::NonZeroUsize, path::PathBuf,
    sync::atomic::AtomicBool,
};
use tera_datacenter::{
    Document, Element, GF_IV, GF_KEY, Value, catalog, export, patcher,
    terrain::{
        self, Control, WorldTerrain,
        client::{self, ClientMaps},
        collision::ContinentCollision,
        geometry,
        ground::Ground,
        paths::PathGraph,
    },
    unpack,
};

struct Options {
    path: PathBuf,
    sheet: Option<String>,
    filter: Option<(String, String)>,
    depth: usize,
    limit: usize,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

impl Options {
    fn parse(args: impl IntoIterator<Item = OsString>) -> io::Result<Self> {
        let mut path = None;
        let mut options = Self {
            path: PathBuf::new(),
            sheet: None,
            filter: None,
            depth: 2,
            limit: 5,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--input" {
                let input = args.next().ok_or_else(|| invalid("Missing --input path"))?;
                if path.replace(input).is_some() {
                    return Err(invalid("Expected one DataCenter file"));
                }
                continue;
            }
            if !arg.to_string_lossy().starts_with("--") {
                if path.replace(arg).is_some() {
                    return Err(invalid("Expected one DataCenter file"));
                }
                continue;
            }
            let value = args
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or_else(|| invalid(format!("Missing value for {}", arg.to_string_lossy())))?;
            match arg.to_str() {
                Some("--sheet") => options.sheet = Some(value),
                Some("--where") => {
                    let (key, value) = value
                        .split_once('=')
                        .filter(|(key, _)| !key.is_empty())
                        .ok_or_else(|| invalid("Use --where field=value"))?;
                    options.filter = Some((key.into(), value.into()));
                }
                Some("--depth") => {
                    options.depth = value
                        .parse::<usize>()
                        .ok()
                        .filter(|depth| *depth <= 16)
                        .ok_or_else(|| invalid("Depth must be between 0 and 16"))?
                }
                Some("--limit") => {
                    options.limit = value
                        .parse::<usize>()
                        .ok()
                        .filter(|limit| (1..=1000).contains(limit))
                        .ok_or_else(|| invalid("Limit must be between 1 and 1000"))?
                }
                _ => return Err(invalid(format!("Unknown option {}", arg.to_string_lossy()))),
            }
        }
        if options.filter.is_some() && options.sheet.is_none() {
            return Err(invalid("--where requires --sheet"));
        }
        options.path = path.map(PathBuf::from).unwrap_or_else(default_datacenter);
        Ok(options)
    }
}

fn matches(doc: &Document, row: Element<'_>, key: &str, expected: &str) -> io::Result<bool> {
    Ok(doc.attributes(row)?.into_iter().any(|(name, value)| {
        name == key
            && match value {
                Value::Text(value) => value == expected,
                Value::Integer(value) => expected.parse() == Ok(value),
                Value::Float(value) => expected.parse() == Ok(value),
                Value::Bool(value) => expected.parse() == Ok(value),
            }
    }))
}

fn dump(
    out: &mut impl io::Write,
    doc: &Document,
    row: Element<'_>,
    depth: usize,
    max_depth: usize,
    remaining: &mut usize,
) -> io::Result<()> {
    if *remaining == 0 {
        return Ok(());
    }
    *remaining -= 1;
    writeln!(
        out,
        "{:indent$}{} {:?}",
        "",
        doc.name(row)?,
        doc.attributes(row)?,
        indent = depth * 2
    )?;
    if depth < max_depth {
        for child in doc.children(row)? {
            if *remaining == 0 {
                break;
            }
            dump(out, doc, child, depth + 1, max_depth, remaining)?;
        }
    }
    Ok(())
}

fn inspect(out: &mut impl io::Write, doc: &Document, options: &Options) -> io::Result<()> {
    let roots = doc.children(doc.root()?)?;
    let Some(sheet) = &options.sheet else {
        let sheets = roots
            .map(|row| doc.name(row))
            .collect::<io::Result<BTreeSet<_>>>()?;
        writeln!(
            out,
            "Revision {}, {} sheet names",
            doc.version,
            sheets.len()
        )?;
        for name in sheets {
            writeln!(out, "{name}")?;
        }
        return Ok(());
    };

    let mut matched = 0;
    for root in roots {
        if doc.name(root)? != *sheet {
            continue;
        }
        let mut pending = vec![(root, 0)];
        while let Some((row, depth)) = pending.pop() {
            if options
                .filter
                .as_ref()
                .map(|(key, value)| matches(doc, row, key, value))
                .transpose()?
                .unwrap_or(true)
            {
                let mut remaining = 1000;
                dump(out, doc, row, 0, options.depth, &mut remaining)?;
                matched += 1;
                if matched == options.limit {
                    return Ok(());
                }
            } else if depth < 32 {
                let children: Vec<_> = doc.children(row)?.collect();
                pending.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
            }
        }
    }
    if matched == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No elements matched",
        ));
    }
    Ok(())
}

/// `terrain`: writes each continent's ground heights from the client's map tiles.
fn build_terrain(args: &[std::ffi::OsString]) -> io::Result<()> {
    let (mut input, mut maps, mut output) = (None, None, None);
    let mut only = Vec::new();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| invalid("Missing value"))?;
        match flag.to_str() {
            Some("--input") => input = Some(value),
            Some("--maps") => maps = Some(value),
            Some("--output") => output = Some(value),
            Some("--continent") => only.push(
                value
                    .to_str()
                    .and_then(|id| id.parse::<i32>().ok())
                    .ok_or_else(|| invalid("--continent takes a number"))?,
            ),
            _ => {
                return Err(invalid(
                    "Usage: terrain [--input FILE] [--maps DIR] [--continent ID]... --output DIR",
                ));
            }
        }
    }
    let input = input.unwrap_or_else(default_datacenter);
    let output = output.ok_or_else(|| invalid("Missing --output directory"))?;
    let maps = maps.unwrap_or_else(|| client::maps_beside(&input));
    let client = ClientMaps::open(&input, client::packages_in(&maps)?)?;
    for part in ["terrain", "collision"] {
        fs::create_dir_all(output.join(part))?;
    }
    let (mut continents, mut tiles, mut placements) = (0, 0, 0);
    for continent in client
        .continents()
        .filter(|id| only.is_empty() || only.contains(id))
    {
        let geometry = terrain::read_continent(
            &client.areas(continent)?,
            client.zones(),
            &whole_machine(None),
            &|_| {},
        )?;
        for path in &geometry.skipped {
            eprintln!("Skipping {}: it is no map package", path.display());
        }
        let file = format!("{continent}.bin");
        if let Some(collision) = &geometry.collision {
            placements += collision.placements().len();
            collision.write(&output.join("collision").join(&file))?;
        }
        if !geometry.terrain.tiles().is_empty() {
            continents += 1;
            tiles += geometry.terrain.tiles().len();
            geometry
                .terrain
                .write(&output.join("terrain").join(&file))?;
        }
    }
    println!(
        "Wrote terrain for {continents} continents ({tiles} tiles) and {placements} collision placements"
    );
    Ok(())
}

/// Nothing cancels a command but the end of its process; it takes `jobs` threads or all.
fn whole_machine(jobs: Option<usize>) -> Control<'static> {
    static NEVER: AtomicBool = AtomicBool::new(false);
    Control {
        jobs: jobs.unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get)
        }),
        cancel: &NEVER,
        on_thread: &|| {},
    }
}

/// `geometry`: terrain, collision and path graphs of every map, finished as a whole. An
/// interrupted run leaves the catalog as it was, and the next one goes on where it ended.
fn build_geometry(args: &[std::ffi::OsString]) -> io::Result<()> {
    let usage = || invalid("Usage: geometry [--input FILE] [--maps DIR] --output DIR [--jobs N]");
    let (mut input, mut maps, mut output, mut jobs) = (None, None, None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(usage)?;
        match flag.to_str() {
            Some("--input") => input = Some(PathBuf::from(value)),
            Some("--maps") => maps = Some(PathBuf::from(value)),
            Some("--output") => output = Some(PathBuf::from(value)),
            Some("--jobs") => {
                let count = value.to_str().and_then(|v| v.parse::<usize>().ok());
                jobs = Some(count.ok_or_else(usage)?);
            }
            _ => return Err(usage()),
        }
    }
    let input = input.unwrap_or_else(default_datacenter);
    let output = output.ok_or_else(usage)?;
    let maps = maps.unwrap_or_else(|| client::maps_beside(&input));
    let staging = geometry::staging(&output);
    let last = std::sync::Mutex::new(String::new());
    let skipped = geometry::build(&input, &maps, &staging, &whole_machine(jobs), &|progress| {
        let line = format!("{:3}% {}", progress.percent, progress.stage);
        let mut last = last.lock().unwrap();
        if *last != line {
            println!("{line}");
            *last = line;
        }
    })?;
    for package in &skipped {
        eprintln!("Skipped {package}: it is no map package");
    }
    geometry::install(&staging, &output).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("The geometry is built but not installed: {error}. Run the command again."),
        )
    })?;
    println!("Wrote the geometry to {}", output.display());
    Ok(())
}

/// Builds each continent's path graph from `<catalog>/terrain` and `<catalog>/collision`
/// into `<catalog>/paths/<continent>.bin`.
fn build_paths(args: &[std::ffi::OsString]) -> io::Result<()> {
    let usage = || invalid("Usage: paths --catalog DIR [--continent ID]... [--jobs N]");
    let (mut catalog, mut only, mut jobs) = (None, Vec::new(), None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(usage)?;
        match flag.to_str() {
            Some("--catalog") => catalog = Some(PathBuf::from(value)),
            Some("--continent") => only.push(
                value
                    .to_str()
                    .and_then(|v| v.parse::<i32>().ok())
                    .ok_or_else(usage)?,
            ),
            Some("--jobs") => {
                jobs = Some(
                    value
                        .to_str()
                        .and_then(|v| v.parse::<usize>().ok())
                        .ok_or_else(usage)?,
                )
            }
            _ => return Err(usage()),
        }
    }
    let catalog = catalog.ok_or_else(usage)?;
    let control = whole_machine(jobs);
    let terrain = WorldTerrain::load(&catalog)?;
    let mut continents = std::collections::BTreeSet::new();
    for directory in ["terrain", "collision"] {
        let Ok(entries) = fs::read_dir(catalog.join(directory)) else {
            continue;
        };
        for entry in entries {
            if let Some(id) = entry?
                .path()
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse::<i32>().ok())
            {
                continents.insert(id);
            }
        }
    }
    let output = catalog.join("paths");
    fs::create_dir_all(&output)?;
    let (mut total_nodes, mut total_bytes) = (0usize, 0u64);
    for continent in continents
        .into_iter()
        .filter(|id| only.is_empty() || only.contains(id))
    {
        let started = std::time::Instant::now();
        let file = catalog.join("collision").join(format!("{continent}.bin"));
        let collision = file
            .exists()
            .then(|| ContinentCollision::read(&file))
            .transpose()?;
        let ground = Ground {
            terrain: terrain.continent(continent),
            collision: collision.as_ref(),
        };
        let graph = PathGraph::build(ground, &control, &|_, _| {})?;
        if graph.is_empty() {
            continue;
        }
        let path = output.join(format!("{continent}.bin"));
        graph.write(&path)?;
        let bytes = fs::metadata(&path)?.len();
        total_nodes += graph.nodes().len();
        total_bytes += bytes;
        println!(
            "{continent}: {} nodes, {:.1} MB in {:.1} s",
            graph.nodes().len(),
            bytes as f64 / 1e6,
            started.elapsed().as_secs_f64()
        );
    }
    println!(
        "Wrote {total_nodes} path nodes ({:.1} MB)",
        total_bytes as f64 / 1e6
    );
    Ok(())
}

fn default_datacenter() -> PathBuf {
    env::var_os("TERA_DATACENTER_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("client/S1Game/S1Data/DataCenter_Final_EUR.dat"))
}

fn load_document(path: &std::path::Path) -> io::Result<Document> {
    Document::parse(unpack(fs::read(path)?, &GF_KEY, &GF_IV)?)
}

struct OutputOptions {
    input: Option<PathBuf>,
    output: PathBuf,
    sheets: BTreeSet<String>,
    format: Option<OsString>,
    reuse: Option<PathBuf>,
    jobs: Option<NonZeroUsize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputCommand {
    Extract,
    Catalog,
    Pack,
}

fn output_options(
    args: impl IntoIterator<Item = OsString>,
    command: OutputCommand,
) -> io::Result<OutputOptions> {
    let mut input = None;
    let mut output = None;
    let mut sheets = BTreeSet::new();
    let (mut format, mut reuse, mut jobs) = (None, None, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| invalid(format!("Missing value for {}", arg.to_string_lossy())))?;
        match arg.to_str() {
            Some("--input") if input.is_none() => input = Some(PathBuf::from(value)),
            Some("--output") if output.is_none() => output = Some(PathBuf::from(value)),
            Some("--sheet") if command == OutputCommand::Extract => {
                sheets.insert(
                    value
                        .into_string()
                        .map_err(|_| invalid("Expected a UTF-8 sheet name"))?,
                );
            }
            Some("--format") if command != OutputCommand::Pack && format.is_none() => {
                format = Some(value);
            }
            Some("--reuse") if command != OutputCommand::Extract && reuse.is_none() => {
                reuse = Some(PathBuf::from(value));
            }
            Some("--jobs") if command == OutputCommand::Catalog && jobs.is_none() => {
                jobs = Some(
                    value
                        .to_str()
                        .and_then(|value| value.parse::<NonZeroUsize>().ok())
                        .ok_or_else(|| invalid("--jobs requires a positive integer"))?,
                );
            }
            _ => {
                return Err(invalid(format!(
                    "Unexpected option {}",
                    arg.to_string_lossy()
                )));
            }
        }
    }
    Ok(OutputOptions {
        input,
        output: output.ok_or_else(|| invalid("Missing --output directory"))?,
        sheets,
        format,
        reuse,
        jobs,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CatalogCheck {
    Validate,
    Audit,
    Coverage,
}

fn check_catalog(args: &[OsString], check: CatalogCheck) -> io::Result<()> {
    use std::io::Write;
    let mut directory = None;
    let mut input = None;
    let mut output = None;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| invalid(format!("Missing value for {}", flag.to_string_lossy())))?;
        let target = match flag.to_str() {
            Some("--catalog") if directory.is_none() => &mut directory,
            Some("--input") if check != CatalogCheck::Validate && input.is_none() => &mut input,
            Some("--output") if check != CatalogCheck::Validate && output.is_none() => &mut output,
            _ => {
                return Err(invalid(format!(
                    "Unexpected option {}",
                    flag.to_string_lossy()
                )));
            }
        };
        *target = Some(PathBuf::from(value));
    }
    let directory = directory.ok_or_else(|| invalid("Missing --catalog directory"))?;
    if check == CatalogCheck::Validate {
        return catalog::validate(&directory, &mut io::stdout().lock());
    }
    let input = input.ok_or_else(|| invalid("Missing --input directory"))?;
    if check == CatalogCheck::Coverage {
        let output = output.ok_or_else(|| invalid("Missing --output directory"))?;
        return catalog::coverage(&input, &directory, &output);
    }
    if let Some(output) = output {
        let mut report = Vec::new();
        catalog::audit(&input, &directory, &mut report)?;
        fs::File::create_new(output)?.write_all(&report)
    } else {
        catalog::audit(&input, &directory, &mut io::stdout().lock())
    }
}

fn compare_extractions(args: &[OsString]) -> io::Result<()> {
    let mut old = None;
    let mut new = None;
    let mut sheets = BTreeSet::new();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| invalid(format!("Missing value for {}", flag.to_string_lossy())))?;
        match flag.to_str() {
            Some("--old") if old.is_none() => old = Some(PathBuf::from(value)),
            Some("--new") if new.is_none() => new = Some(PathBuf::from(value)),
            Some("--sheet") => {
                sheets.insert(
                    value
                        .to_str()
                        .ok_or_else(|| invalid("Expected a UTF-8 sheet name"))?
                        .to_owned(),
                );
            }
            _ => {
                return Err(invalid(format!(
                    "Unexpected option {}",
                    flag.to_string_lossy()
                )));
            }
        }
    }
    let old = old.ok_or_else(|| invalid("Missing --old directory"))?;
    let new = new.ok_or_else(|| invalid("Missing --new directory"))?;
    export::diff(&old, &new, &sheets, &mut io::stdout().lock())
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.iter().any(|arg| arg == "--help") {
        println!(
            "tera-datacenter inspect [--input FILE] [--sheet NAME [--where FIELD=VALUE] [--depth N] [--limit N]]\n\
             tera-datacenter extract [--input FILE] --output NEW_DIRECTORY [--format json|xml] [--sheet NAME]...\n\
             tera-datacenter catalog --input EXTRACTED_DIRECTORY --output NEW_DIRECTORY [--format json|binary] [--jobs N] [--reuse PREVIOUS_CATALOG]\n\
             tera-datacenter build-catalog [--input FILE] --output NEW_DIRECTORY [--format json|binary]
             tera-datacenter check-catalog --catalog CATALOG_DIRECTORY
             tera-datacenter pack --input CATALOG_DIRECTORY --output NEW_DIRECTORY [--reuse PREVIOUS_BINARY_CATALOG]\n\
             tera-datacenter world-tables --input WORLD_JSON --output TABLE_DIRECTORY [--check]\n\
             tera-datacenter validate --catalog CATALOG_DIRECTORY\n\
             tera-datacenter audit --input EXTRACTED_DIRECTORY --catalog CATALOG_DIRECTORY [--output REPORT_JSON]\n\
             tera-datacenter coverage --input EXTRACTED_DIRECTORY --catalog CATALOG_DIRECTORY --output NEW_DIRECTORY\n\
             tera-datacenter diff --old EXTRACTED_DIRECTORY --new EXTRACTED_DIRECTORY [--sheet NAME]...\n\
             tera-datacenter find-string <NEEDLE> [DATACENTER_FILE]\n\
             tera-datacenter patch-datacenter <PATCH_JSON> [DATACENTER_FILE]\n\
             tera-datacenter restore-datacenter [DATACENTER_FILE]
             tera-datacenter terrain [--input FILE] [--maps CLIENT_MAPS_DIRECTORY] [--continent ID]... --output CATALOG_DIRECTORY
             tera-datacenter geometry [--input FILE] [--maps CLIENT_MAPS_DIRECTORY] --output CATALOG_DIRECTORY [--jobs N]
             tera-datacenter paths --catalog CATALOG_DIRECTORY [--continent ID]... [--jobs N]"
        );
        return Ok(());
    }
    if let Some(cmd) = args.first().and_then(|s| s.to_str()) {
        match cmd {
            "inspect" => {
                let options = Options::parse(args.into_iter().skip(1))?;
                let document = load_document(&options.path)?;
                return inspect(&mut io::stdout().lock(), &document, &options);
            }
            "extract" => {
                let options = output_options(args.into_iter().skip(1), OutputCommand::Extract)?;
                let format = match options.format.as_deref().map(|value| value.to_str()) {
                    None | Some(Some("json")) => export::ExtractFormat::Json,
                    Some(Some("xml")) => export::ExtractFormat::Xml,
                    _ => return Err(invalid("Extraction format must be json or xml")),
                };
                let document = load_document(&options.input.unwrap_or_else(default_datacenter))?;
                return export::extract_as(&document, &options.output, &options.sheets, format);
            }
            "catalog" => {
                let options = output_options(args.into_iter().skip(1), OutputCommand::Catalog)?;
                let binary = match options.format.as_deref().map(|value| value.to_str()) {
                    None | Some(Some("json")) => false,
                    Some(Some("binary")) => true,
                    _ => return Err(invalid("Catalog format must be json or binary")),
                };
                let input = options
                    .input
                    .ok_or_else(|| invalid("Missing --input directory"))?;
                let reused = catalog::generate_with(
                    &input,
                    &options.output,
                    catalog::GenerateOptions {
                        jobs: options.jobs,
                        reuse: options.reuse.as_deref(),
                        binary,
                    },
                )?;
                if options.reuse.is_some() {
                    println!(
                        "{}",
                        if reused {
                            "Reused verified catalog"
                        } else {
                            "Rebuilt catalog"
                        }
                    );
                }
                return Ok(());
            }
            "pack" => {
                let options = output_options(args.into_iter().skip(1), OutputCommand::Pack)?;
                let input = options
                    .input
                    .ok_or_else(|| invalid("Missing --input directory"))?;
                let reused = catalog::pack(&input, &options.output, options.reuse.as_deref())?;
                if options.reuse.is_some() {
                    println!("Reused {reused} verified binary tables");
                }
                return Ok(());
            }
            "build-catalog" => return build_catalog(&args[1..]),
            "terrain" => return build_terrain(&args[1..]),
            "paths" => return build_paths(&args[1..]),
            "geometry" => return build_geometry(&args[1..]),
            "check-catalog" => {
                return match args.get(1..3) {
                    Some([flag, path]) if flag == "--catalog" => {
                        catalog::check_current(std::path::Path::new(path))
                    }
                    _ => Err(invalid("Usage: check-catalog --catalog CATALOG_DIRECTORY")),
                };
            }
            "world-tables" => return world_tables(&args[1..]),
            "validate" => return check_catalog(&args[1..], CatalogCheck::Validate),
            "audit" => return check_catalog(&args[1..], CatalogCheck::Audit),
            "coverage" => return check_catalog(&args[1..], CatalogCheck::Coverage),
            "diff" => return compare_extractions(&args[1..]),
            "find-string" => {
                let needle = args
                    .get(1)
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| invalid("Usage: find-string <NEEDLE> [DATACENTER_FILE]"))?;
                let path = args
                    .get(2)
                    .map(PathBuf::from)
                    .unwrap_or_else(default_datacenter);
                let raw = unpack(fs::read(&path)?, &GF_KEY, &GF_IV)?;
                let offsets = patcher::find_utf16le(&raw, needle);
                println!("Found {} occurrence(s) of {:?}", offsets.len(), needle);
                for offset in offsets {
                    println!("  0x{offset:08X}");
                }
                return Ok(());
            }
            "patch-datacenter" => {
                let patch_json = args.get(1).map(PathBuf::from).ok_or_else(|| {
                    invalid("Usage: patch-datacenter <PATCH_JSON> [DATACENTER_FILE]")
                })?;
                let path = args
                    .get(2)
                    .map(PathBuf::from)
                    .unwrap_or_else(default_datacenter);
                let patches = patcher::load_patches(&patch_json)?;
                let count = patcher::patch_file(&path, &patches)?;
                println!(
                    "Applied {count} string replacement(s) to {}",
                    path.display()
                );
                return Ok(());
            }
            "restore-datacenter" => {
                let path = args
                    .get(1)
                    .map(PathBuf::from)
                    .unwrap_or_else(default_datacenter);
                patcher::restore_file(&path)?;
                println!("Restored {} from backup.", path.display());
                return Ok(());
            }
            _ => {}
        }
    }
    let options = Options::parse(args)?;
    let document = load_document(&options.path)?;
    inspect(&mut io::stdout().lock(), &document, &options)
}

/// Builds the server's runtime catalog straight from a client DataCenter: an image-only
/// extraction into a staging directory next to the output (no element dump), the catalog,
/// then the staging directory is removed. This is what the launcher runs on first start.
fn build_catalog(args: &[OsString]) -> io::Result<()> {
    let mut input = None;
    let mut output = None;
    let mut binary = false;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| invalid(format!("Missing value for {}", flag.to_string_lossy())))?;
        match flag.to_str() {
            Some("--input") => input = Some(PathBuf::from(value)),
            Some("--output") => output = Some(PathBuf::from(value)),
            Some("--format") => {
                binary = match value.to_str() {
                    Some("json") => false,
                    Some("binary") => true,
                    _ => return Err(invalid("Catalog format must be json or binary")),
                }
            }
            _ => {
                return Err(invalid(format!(
                    "Unknown option {}",
                    flag.to_string_lossy()
                )));
            }
        }
    }
    let output = output.ok_or_else(|| invalid("Missing --output directory"))?;
    // A fresh install has no `data/` folder yet.
    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    catalog::build_from_datacenter(&input.unwrap_or_else(default_datacenter), &output, binary)
}

fn world_tables(args: &[OsString]) -> io::Result<()> {
    let mut args = args.iter();
    let (mut input, mut output, mut check) = (None, None, false);
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--check") => check = true,
            Some("--input") if input.is_none() => input = args.next().map(PathBuf::from),
            Some("--output") if output.is_none() => output = args.next().map(PathBuf::from),
            _ => {
                return Err(invalid(format!(
                    "Unexpected option {}",
                    flag.to_string_lossy()
                )));
            }
        }
    }
    let input = input.ok_or_else(|| invalid("Missing --input world-content JSON"))?;
    let output = output.ok_or_else(|| invalid("Missing --output table directory"))?;
    let document: serde_json::Value = serde_json::from_slice(&std::fs::read(&input)?)?;
    if check {
        let tables = tera_datacenter::world_tables::read_dir(&output)?;
        let mut expected = document;
        if let Some(object) = expected.as_object_mut() {
            for (section, _) in tera_datacenter::world_tables::SECTIONS {
                object
                    .entry(*section)
                    .or_insert_with(|| serde_json::Value::Array(Vec::new()));
            }
        }
        if tables != expected {
            return Err(invalid(format!(
                "{} does not match {}; rerun world-tables",
                output.display(),
                input.display()
            )));
        }
        println!("World-content tables match {}", input.display());
        return Ok(());
    }
    for (table, rows) in tera_datacenter::world_tables::write(&document, &output)? {
        println!("{table}: {rows} rows");
    }
    Ok(())
}
