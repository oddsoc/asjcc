//  SPDX-License-Identifier: MIT
/*
 *  Copyright (c) 2025 Andrew Scott-Jones
 *
 *  Permission is hereby granted, free of charge, to any person obtaining a
 *  copy of this software and associated documentation files (the "Software"),
 *  to deal in the Software without restriction, including without limitation
 *  the rights to use, copy, modify, merge, publish, distribute, sublicense,
 *  and/or sell copies of the Software, and to permit persons to whom the
 *  Software is furnished to do so, subject to the following conditions:
 *
 *  The above copyright notice and this permission notice shall be included in
 *  all copies or substantial portions of the Software.
 *
 *  THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
 *  OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 *  FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 *  AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 *  LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 *  FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 *  DEALINGS IN THE SOFTWARE.
 */

use std::env;
use std::fmt::Display;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::abi::set_abi;
use crate::air::optimise::{Optimisations, optimise};
use crate::air::{self, block_order, inline, maths, rotate, ssa, tail_calls};
use crate::errors::Error;
use crate::expr::Folder;
use crate::jumps::check_jumps;
use crate::preprocessing::{Preprocessor, PreprocessorOption, pad};
use crate::standard::Standard;
use crate::target::{Output, Target};
use crate::tokenising::*;
use crate::walk::Pass;
use crate::{ast::*, parsing::Parser, semantics::*, symtab::SymTab, types::*};

// How far to go with the files. If more than one is asked for, it's the last of
// these.
#[derive(Debug, Default, Clone, Copy, PartialEq, PartialOrd)]
enum Action {
    #[default]
    Compile,
    Tokenise,
    Parse,
    // Compiles, and prints what the program is lowered to along the way.
    Codegen,
    Preprocess,
}

#[derive(Debug, Default, Clone)]
pub struct Config {
    action: Action,
    no_link: bool,
    output_asm: bool,
    output_dir: Option<PathBuf>,
    link_to: Vec<String>,
    preprocessor_options: Vec<PreprocessorOption>,
    optimise: Optimisations,
    debug: bool,
    // Whether the code can be used in a shared library, whatever is made now.
    is_pic: bool,
    output: Output,
    standard: Standard,
    target: Target,
    sysroot: Option<String>,
}

impl Config {
    // What the code has to work in. A program's code can be simpler than a
    // library's, even with -fPIC.
    fn code_for(&self) -> Output {
        if self.is_pic && self.output == Output::Program {
            Output::SharedLibrary
        } else {
            self.output
        }
    }
}

const USAGE: &str = "\
Options:
  -E                 Only preprocess the input file(s)
  --lex              Only lex the input file(s)
  --parse            Only check the input file(s) for errors
  --codegen          Generate code and print debug output
  -S                 Produce assembly output (.s) files
  -c                 Compile only; do not link
  -g                 Include information for debuggers
  -fPIC              Generate code which can go in a shared library
  -pie               Make a program which can be loaded anywhere in memory
  -shared            Make a shared library, using -fPIC
  -std=<standard>    Compile c17, the default, or c23
  --target=<target>  Compile for x86_64-linux-gnu, the default,
                     riscv64-linux-gnu, riscv64y-none-elf or
                     riscv64y-unknown-freebsd
  --sysroot=<dir>    Use the headers and libraries in <dir>
  -O0                Don't optimise, which is the default
  -O1                Enable the optimisations below, other than
                     --inline-longer-functions
  -O2                Enable all of the optimisations below
  --use-maths-instructions
                     Use an instruction instead of calling fabs or sqrt
  --inline-functions Put short functions where they're called, unless -g is
                     used
  --inline-longer-functions
                     Do the same for longer ones which are called in loops,
                     and for functions which call themselves
  --rotate-loops     Test whether a loop carries on at the end of it
  --fold-constants   Evaluate constant expressions
  --simplify-arithmetic
                     Avoid multiplying and dividing by constants, where
                     possible
  --expand-copies    Copy or set a few bytes without calling memcpy or memset
  --eliminate-unreachable-code
                     Remove code which can never run
  --split-structs    Keep the members of a struct in registers, where possible
  --eliminate-common-subexpressions
                     Don't work out the same value more than once
  --propagate-copies Use the source of a copy in its place
  --follow-known-branches
                     Don't test what's already known
  --move-loop-invariants
                     Do what's the same each time round a loop only once
  --keep-running-totals
                     Keep what a loop changes in memory in a register until
                     the loop ends
  --step-addresses   Move a pointer on each time round a loop, rather than
                     multiplying to find where it should be
  --combine-range-checks
                     Find whether a number is in a range with one comparison
  --use-conditional-moves
                     Choose between two values without a branch
  --eliminate-dead-stores
                     Remove writes which are never read
  --use-tail-calls   Jump to a function which is called last, so that it
                     returns straight to the caller, unless -g is used
  --reorder-blocks   Put the code which is likely to run next after each
                     branch, and what's unlikely to run at the end, unless -g
                     is used
  --shorten-instructions
                     Use smaller instructions which do the same thing
  --omit-frame-pointer
                     Don't keep a pointer to the frame in functions which have
                     nothing on the stack, unless -g is used
  --free-frame-pointer
                     Find what's on the stack from the stack pointer, so that
                     the frame pointer isn't needed, unless -g is used
  --reuse-reloads    Don't load a value from the stack into a register which
                     still has it
  --load-whole-registers
                     Load one or two bytes into all of a register, so as not to
                     wait for what's in the rest of it
  --make-constants   Make floating point constants from integers, instead of
                     loading them, where it's quicker
  --clear-with-memset
                     Call memset to clear large variables
  --share-addresses  Don't make the same address or constant more than once
  --share-loads      Don't load the same variable again if it can't have
                     changed
  -o <output>        Write output to <output>
  -l <library>       Link against <library>
  -D <name>[=value]  Define a macro
  -U <name>          Undefine a macro
  -I <dir>           Search <dir> for headers
  --help             Show this help message and exit";

fn fail(message: impl Display) -> ! {
    eprintln!("{message}");
    std::process::exit(1);
}

fn parse_option_arg<'a>(
    args: &'a [String],
    i: &mut usize,
    prefix: &str,
) -> &'a str {
    let rest = &args[*i][prefix.len()..];
    if !rest.is_empty() {
        return rest;
    }
    *i += 1;
    args.get(*i)
        .unwrap_or_else(|| fail(format!("missing argument for {prefix}")))
}

pub fn parse_args(args: &[String]) -> (Vec<PathBuf>, Config) {
    let mut config = Config::default();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut i = 1;

    while i < args.len() {
        let arg = args[i].as_str();
        let mut option = |prefix| parse_option_arg(args, &mut i, prefix);
        let action = match arg {
            "-E" => Action::Preprocess,
            "--lex" => Action::Tokenise,
            "--parse" => Action::Parse,
            "--codegen" => Action::Codegen,
            _ => Action::Compile,
        };

        match arg {
            _ if action != Action::Compile => {
                if action > config.action {
                    config.action = action;
                }
            }
            "-S" => config.output_asm = true,
            "-c" => config.no_link = true,
            "-g" => config.debug = true,
            "-fPIC" | "-fpic" => config.is_pic = true,
            "-pie" => config.output = Output::PositionIndependentProgram,
            "-shared" => config.output = Output::SharedLibrary,
            _ if let Some(level) = arg.strip_prefix("-O") => {
                config.optimise = Optimisations::for_level(level)
                    .unwrap_or_else(|| fail(format!("unknown option: {arg}")));
            }
            _ if let Some(name) = arg.strip_prefix("--")
                && config.optimise.enable(name) => {}
            "--help" => {
                eprintln!(
                    "Usage: {} [options] <c-file> [<c-file> ...]\n\n{USAGE}",
                    args[0]
                );
                std::process::exit(0);
            }
            _ if arg.starts_with("-o") => {
                if config.output_dir.is_some() {
                    fail("-o already specified");
                }
                config.output_dir = Some(option("-o").into());
            }
            _ if arg.starts_with("-l") => {
                config.link_to.push(option("-l").to_string());
            }
            _ if arg.starts_with("-D") => {
                let option = PreprocessorOption::Define(option("-D").into());
                config.preprocessor_options.push(option);
            }
            _ if arg.starts_with("-U") => {
                let option = PreprocessorOption::Undefine(option("-U").into());
                config.preprocessor_options.push(option);
            }
            _ if arg.starts_with("-I") => {
                let option = PreprocessorOption::Directory(option("-I").into());
                config.preprocessor_options.push(option);
            }
            _ if let Some(name) = arg.strip_prefix("-std=") => {
                config.standard =
                    Standard::from_name(name).unwrap_or_else(|| {
                        fail(format!("unknown standard: {name}"))
                    });
            }
            _ if let Some(name) = arg.strip_prefix("--target=") => {
                config.target = Target::from_name(name)
                    .unwrap_or_else(|| fail(format!("unknown target: {name}")));
            }
            _ if let Some(path) = arg.strip_prefix("--sysroot=") => {
                let option = PreprocessorOption::Sysroot(path.into());
                config.preprocessor_options.push(option);
                config.sysroot = Some(path.to_string());
            }
            _ if arg.starts_with('-') => {
                fail(format!("unknown option: {arg}"));
            }
            _ => files.push(PathBuf::from(arg)),
        }
        i += 1;
    }

    if files.is_empty() {
        fail("no source files provided.");
    }
    if config.code_for() != Output::Program {
        if !config.target.has_position_independent_code() {
            fail(
                "-fPIC, -pie and -shared aren't supported for this target yet",
            );
        }
        // These come first, so that -U can remove them.
        let macros = ["__PIC__=2", "__pic__=2"]
            .map(|name| PreprocessorOption::Define(name.into()));
        config.preprocessor_options.splice(0..0, macros);
    }
    if config.debug {
        // A debugger couldn't find the variables of what was inlined.
        config.optimise.inline_functions = false;
        config.optimise.inline_longer_functions = false;
        // Moving blocks would leave its scopes in the wrong places.
        config.optimise.reorder_blocks = false;
        // The functions which make them would be missing from a backtrace.
        config.optimise.use_tail_calls = false;
        // It finds the frame from the frame pointer.
        config.optimise.omit_frame_pointer = false;
    }
    if !config.target.has_conditional_moves() {
        config.optimise.use_conditional_moves = false;
    }
    if !config.target.allows_unaligned() {
        config.optimise.expand_copies = false;
    }

    if config.output_dir.is_none()
        && config.action < Action::Codegen
        && !config.output_asm
    {
        config.output_dir = Some(match &files[..] {
            [c_file] if c_file.file_stem().is_none() => {
                fail(format!("invalid C file path: {}", c_file.display()));
            }
            [c_file] => {
                c_file.with_extension(if config.no_link { "o" } else { "" })
            }
            _ => PathBuf::from("a.out"),
        });
    }

    (files, config)
}

// Create a new directory so that concurrent compiles don't share files.
fn create_temp_dir() -> PathBuf {
    let base = env::temp_dir();
    let pid = std::process::id();
    let mut n = 0;

    loop {
        let dir = base.join(format!("asjcc-{}-{}", pid, n));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
            Err(e) => fail(format!("failed to create {}: {e}", dir.display())),
        }
    }
}

// The text of a file, and what's needed to show errors in it.
struct Source {
    text: String,
    preprocessor: Preprocessor,
}

impl Source {
    fn load(c_file: &Path, config: &Config) -> Self {
        let mut preprocessor =
            Preprocessor::new(config.standard, config.target);
        let result = preprocessor
            .add_predefined()
            .and_then(|()| {
                preprocessor.add_options(&config.preprocessor_options)
            })
            .and_then(|()| {
                preprocessor.run(c_file).unwrap_or_else(|e| {
                    fail(format!("failed to read {}: {e}", c_file.display()))
                })
            });

        match result {
            Ok(text) => Self { text, preprocessor },
            Err(failure) => {
                preprocessor.report(&failure);
                std::process::exit(1);
            }
        }
    }

    // The text with what the tokeniser needs at the end.
    fn load_for_tokeniser(c_file: &Path, config: &Config) -> Self {
        let source = Self::load(c_file, config);
        Self {
            text: pad(source.text),
            ..source
        }
    }

    fn fail(&self, errors: &[Error]) -> ! {
        self.preprocessor.report_errors(errors);
        std::process::exit(1);
    }
}

fn parse_source(source: &Source, standard: Standard) -> AstStage<'_> {
    let mut symtab = SymTab::new();
    let mut parser = Parser::new(
        &source.text,
        standard,
        source.preprocessor.packing(),
        &mut symtab,
    )
    .unwrap_or_else(|e| source.fail(&[e]));
    let (arena, root) =
        parser.parse().unwrap_or_else(|errors| source.fail(&errors));

    AstStage {
        arena,
        root,
        symtab,
    }
}

fn verify(stage: &mut AstStage, source: &Source) {
    let mut passes = ((TypeAnnotator::default(), Analyser::default()), Folder);
    let result = passes.walk_roots(stage);
    source
        .preprocessor
        .report_warnings(&stage.arena.take_warnings());
    if let Err(e) = result {
        source.fail(&[e]);
    }

    let ((annotator, _), _) = passes;
    let result = annotator
        .verify_decls(stage)
        .and_then(|()| check_jumps(stage));
    if let Err(e) = result {
        source.fail(&[e]);
    }
}

// Prints the preprocessed files, or writes them to the output file.
fn preprocess_only(files: &[PathBuf], config: &Config) {
    let output: String = files
        .iter()
        .map(|c_file| Source::load(c_file, config).text)
        .collect();

    let written = match &config.output_dir {
        Some(path) => fs::write(path, output),
        None => std::io::stdout().write_all(output.as_bytes()),
    };
    if let Err(e) = written {
        fail(format!("failed to write the output: {e}"));
    }
}

fn tokenise(files: &[PathBuf], config: &Config) {
    for c_file in files {
        let source = Source::load_for_tokeniser(c_file, config);
        let mut tokeniser =
            Tokeniser::new(&source.text).with_standard(config.standard);
        let mut nr_tokens: usize = 0;
        for tok in &mut tokeniser {
            if let Err(e) = tok {
                source.fail(&[e]);
            }
            nr_tokens += 1;
        }
        println!("{nr_tokens} tokens");
    }
}

fn parse(files: &[PathBuf], config: &Config) {
    for c_file in files {
        let source = Source::load_for_tokeniser(c_file, config);
        let mut stage = parse_source(&source, config.standard);
        verify(&mut stage, &source);
    }
}

fn codegen(files: &[PathBuf], config: &Config) {
    let debug = config.action == Action::Codegen;
    let emit_asm = config.output_asm;
    let emit = emit_asm || config.output_dir.is_some();
    let mut mirs = Vec::new();

    for c_file in files {
        let source = Source::load_for_tokeniser(c_file, config);
        let mut stage = parse_source(&source, config.standard);
        verify(&mut stage, &source);

        let preprocessor = config.debug.then_some(&source.preprocessor);
        let inlines = config.optimise.inlines();
        let mut ir = air::generate(&stage, preprocessor, inlines);
        if config.optimise.use_maths_instructions {
            maths::run(&mut ir, config.target.maths_sets_errno());
        }
        if inlines {
            inline::run(
                &mut ir,
                config.optimise.inline_longer_functions,
                config.code_for().is_replaceable(),
            );
        }
        if config.optimise.rotate_loops {
            rotate::run(&mut ir);
        }
        ssa::build(&mut ir);
        optimise(&mut ir, &config.optimise);
        if config.optimise.use_tail_calls {
            tail_calls::run(&mut ir, config.target.is_purecap());
        }
        if config.optimise.reorder_blocks {
            block_order::run(&mut ir);
        }
        if debug {
            println!("Air: {:#?}", ir);
        }

        let mir =
            config
                .target
                .generate(ir, &config.optimise, config.code_for());
        if debug {
            println!("Mir: {:#?}", mir);
        }

        if emit {
            mirs.push((c_file, mir));
        }
    }

    if !emit {
        return;
    }

    // Nothing is written until every file has compiled.
    let temp_dir = (!emit_asm).then(create_temp_dir);
    let mut s_files: Vec<String> = Vec::new();

    for (i, (c_file, mir)) in mirs.iter().enumerate() {
        let s_file = match &temp_dir {
            Some(temp_dir) => {
                let dir = temp_dir.join(i.to_string());
                fs::create_dir(&dir).unwrap();
                dir.join(c_file.file_name().unwrap()).with_extension("s")
            }
            None => c_file.with_extension("s"),
        };
        let s_file = s_file.to_str().unwrap().to_string();
        mir.emit(&s_file);
        s_files.push(s_file);
    }

    let assembled = config
        .output_dir
        .as_ref()
        .is_none_or(|output| assemble(&s_files, output, config));

    if let Some(temp_dir) = temp_dir {
        let _ = fs::remove_dir_all(temp_dir);
    }

    if !assembled {
        std::process::exit(1);
    }
}

fn assemble(s_files: &[String], output: &Path, config: &Config) -> bool {
    let (linker, options) = config.target.linker();
    let mut cmd = Command::new(linker);

    if config.no_link {
        cmd.arg("-c");
    }

    cmd.args(s_files)
        .args(options)
        .args(config.target.output_option(config.output))
        .arg("-o")
        .arg(output);

    if let Some(sysroot) = &config.sysroot {
        cmd.arg(format!("--sysroot={sysroot}"));
    }

    for lib in &config.link_to {
        cmd.arg(format!("-l{}", lib));
    }

    match cmd.status() {
        Ok(status) => status.success(),
        Err(e) => {
            eprintln!("failed to run {linker}: {e}");
            false
        }
    }
}

pub fn run(files: &[PathBuf], config: &Config) {
    set_abi(config.target.abi());

    match config.action {
        Action::Compile | Action::Codegen => codegen(files, config),
        Action::Tokenise => tokenise(files, config),
        Action::Parse => parse(files, config),
        Action::Preprocess => preprocess_only(files, config),
    }
}
