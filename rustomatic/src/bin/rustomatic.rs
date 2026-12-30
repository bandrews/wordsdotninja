//! Command-line front end. Every original Nutrimatic tool is a subcommand;
//! when the executable is invoked through a symlink or copy named after a
//! tool (e.g. `find-expr`) that subcommand is selected automatically, so it
//! can stand in for the C++ binaries.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};

use rustomatic::expr::{compile_with_limits, Limits};
use rustomatic::index::{Index, IndexWalker};
use rustomatic::search::{
    format_g8, AnagramFilter, ExprFilter, PhoneFilter, SearchDriver, SearchFilter, DEFAULT_RESTART,
};
use rustomatic::tools::{make_index, markup, merge};

#[derive(Parser)]
#[command(name = "rustomatic", version, about = "Nutrimatic pattern search, in Rust")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Search an index for strings matching an expression.
    FindExpr {
        index: PathBuf,
        expression: String,
        /// Stop after this many results.
        #[arg(long)]
        limit: Option<usize>,
        /// Stop after this many search steps (the `# N` progress counter).
        #[arg(long)]
        max_computation: Option<u64>,
        /// Maximum number of automaton states when compiling the expression.
        #[arg(long, default_value_t = Limits::default().max_states)]
        max_states: usize,
    },
    /// Search an index for phrases using exactly the given letters.
    FindAnagrams { index: PathBuf, letters: String },
    /// Search an index for phrases that spell the given phone digits.
    FindPhoneWords { index: PathBuf, digits: String },
    /// Print every entry of an index in alphabetical order.
    DumpIndex { index: PathBuf },
    /// Walk the index from a starting path, most frequent children first.
    ExploreIndex {
        index: PathBuf,
        path: String,
        /// How many levels to descend (default: length of the path).
        depth: Option<usize>,
    },
    /// Read article text on stdin and write `<prefix>.NNNNN.index` files.
    MakeIndex { prefix: String },
    /// Merge indexes, keeping phrases seen at least `min` times.
    MergeIndexes {
        min: i64,
        /// Input index files followed by the output file.
        #[arg(required = true, num_args = 2..)]
        files: Vec<PathBuf>,
    },
    /// Strip MediaWiki markup from a pages-articles XML dump on stdin.
    RemoveMarkup,
    /// Run the HTTP API server.
    Serve(rustomatic::server::ServeArgs),
}

const TOOL_NAMES: &[&str] = &[
    "find-expr",
    "find-anagrams",
    "find-phone-words",
    "dump-index",
    "explore-index",
    "make-index",
    "merge-indexes",
    "remove-markup",
    "serve",
];

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().collect();
    // Busybox-style dispatch on the executable name.
    if let Some(stem) = args.first().and_then(|a| Path::new(a).file_stem()).and_then(|s| s.to_str()) {
        if TOOL_NAMES.contains(&stem) {
            args.insert(1, stem.to_string());
        }
    }
    let cli = Cli::parse_from(args);
    match run(cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // A closed stdout (e.g. `| head`) is a normal way to stop.
            if let Some(io_err) = e.downcast_ref::<io::Error>() {
                if io_err.kind() == io::ErrorKind::BrokenPipe {
                    return ExitCode::SUCCESS;
                }
            }
            let _ = writeln!(io::stderr(), "error: {}", e);
            ExitCode::from(1)
        }
    }
}

fn open_index(path: &Path) -> Result<Arc<Index>, String> {
    Index::open(path).map_err(|e| format!("can't open \"{}\": {}", path.display(), e))
}

/// Print results the way the C++ `PrintAll` does: `score text` per line
/// with trailing spaces removed, plus a `# N` progress line every 100000
/// search steps.
fn print_all<F: SearchFilter>(
    mut driver: SearchDriver<F>,
    limit: Option<usize>,
    max_computation: Option<u64>,
) -> io::Result<()> {
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let mut printed = 0usize;
    let mut reported: u64 = 0;
    let budget = max_computation.unwrap_or(u64::MAX);
    loop {
        if driver.steps() >= budget {
            break;
        }
        let steps_target = (reported + 100_000).min(budget);
        match driver.next_within(steps_target) {
            Some(r) => {
                let text = trim_trailing_spaces(r.text);
                out.write_all(format_g8(r.score).as_bytes())?;
                out.write_all(b" ")?;
                out.write_all(text)?;
                out.write_all(b"\n")?;
                printed += 1;
                if limit.map(|l| printed >= l).unwrap_or(false) {
                    break;
                }
            }
            None => {
                if driver.is_done() {
                    break;
                }
                reported = driver.steps();
                writeln!(out, "# {}", reported)?;
                out.flush()?;
            }
        }
    }
    out.flush()
}

fn trim_trailing_spaces(text: &[u8]) -> &[u8] {
    let mut end = text.len();
    while end > 0 && text[end - 1] == b' ' {
        end -= 1;
    }
    &text[..end]
}

fn run(command: Command) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        Command::FindExpr { index, expression, limit, max_computation, max_states } => {
            if expression.is_empty() {
                return Err("expression must not be empty".into());
            }
            let limits = Limits { max_states };
            // Require a trailing space so matches are complete words.
            let dfa = compile_with_limits(&format!("({}) ", expression), &limits)
                .map_err(|e| format!("can't parse \"{}\": {}", expression, e))?;
            let index = open_index(&index)?;
            let driver = SearchDriver::new(index, ExprFilter::new(&dfa), DEFAULT_RESTART);
            print_all(driver, limit, max_computation)?;
        }
        Command::FindAnagrams { index, letters } => {
            let filter = AnagramFilter::try_new(letters.as_bytes())?;
            let index = open_index(&index)?;
            print_all(SearchDriver::new(index, filter, DEFAULT_RESTART), None, None)?;
        }
        Command::FindPhoneWords { index, digits } => {
            let index = open_index(&index)?;
            print_all(SearchDriver::new(index, PhoneFilter::new(digits.as_bytes()), DEFAULT_RESTART), None, None)?;
        }
        Command::DumpIndex { index } => {
            let index = open_index(&index)?;
            let stdout = io::stdout();
            let mut out = BufWriter::new(stdout.lock());
            let mut walker = IndexWalker::all(index)?;
            while let Some(text) = walker.text() {
                write!(out, "{:5} [", walker.count)?;
                out.write_all(text)?;
                out.write_all(b"]\n")?;
                walker.advance()?;
            }
            out.flush()?;
        }
        Command::ExploreIndex { index, path, depth } => {
            let index = open_index(&index)?;
            let depth = match depth {
                Some(0) => return Err("invalid depth 0".into()),
                Some(d) => d,
                None => path.len(),
            };
            let stdout = io::stdout();
            let mut out = BufWriter::new(stdout.lock());
            writeln!(out, "Root ({}) @{}", index.total(), index.root().0)?;
            let mut sofar = Vec::new();
            explore(&index, index.root(), index.total(), path.as_bytes(), depth, &mut sofar, &mut out)?;
            out.flush()?;
        }
        Command::MakeIndex { prefix } => {
            if prefix.starts_with('-') {
                return Err("usage: make-index outfileprefix < textfile.txt".into());
            }
            let stdin = io::stdin();
            let mut chains = Vec::new();
            let mut file_count = 0usize;
            let mut flush = |chains: &mut Vec<Vec<u8>>| -> io::Result<()> {
                let name = format!("{}.{:05}.index", prefix, file_count);
                file_count += 1;
                let file = File::create(&name)?;
                make_index::write_chains(chains, BufWriter::new(file))?.flush()
            };
            make_index::collect_chains(stdin.lock(), &mut chains, &mut flush)?;
            if !chains.is_empty() {
                flush(&mut chains)?;
            }
        }
        Command::MergeIndexes { min, files } => {
            if min <= 0 {
                return Err(format!("illegal frequency threshold \"{}\"", min).into());
            }
            let (output, inputs) = files.split_last().expect("clap requires two files");
            if output.exists() {
                return Err(format!("output \"{}\" already exists", output.display()).into());
            }
            let mut indexes = Vec::new();
            for path in inputs {
                let index = open_index(path)?;
                if index.total() == 0 {
                    eprintln!("warning: empty input \"{}\"", path.display());
                }
                indexes.push(index);
            }
            let file = File::create(output)?;
            merge::merge_indexes(indexes, min, BufWriter::new(file))?.flush()?;
        }
        Command::RemoveMarkup => {
            let stdin = io::stdin();
            let stdout = io::stdout();
            let mut out = BufWriter::new(stdout.lock());
            markup::process_xml(BufReader::new(stdin.lock()), &mut out)?;
        }
        Command::Serve(args) => {
            rustomatic::server::run(args)?;
        }
    }
    Ok(())
}

fn explore<W: Write>(
    index: &Arc<Index>,
    node: rustomatic::index::Node,
    count: i64,
    path: &[u8],
    depth: usize,
    sofar: &mut Vec<u8>,
    out: &mut W,
) -> Result<(), Box<dyn std::error::Error>> {
    if depth == 0 {
        return Ok(());
    }
    let mut children = Vec::new();
    let rest = match path.split_first() {
        Some((&first, rest)) => {
            index.children_in_range(node, count, first, first, &mut children)?;
            rest
        }
        None => {
            index.children(node, count, &mut children)?;
            path
        }
    };
    children.sort_by_key(|c| std::cmp::Reverse(c.count));
    for child in children {
        sofar.push(child.ch);
        out.write_all(sofar)?;
        writeln!(out, " ({}) @{}", child.count, child.next.0 as i64)?;
        explore(index, child.next, child.count, rest, depth - 1, sofar, out)?;
        sofar.pop();
    }
    Ok(())
}
