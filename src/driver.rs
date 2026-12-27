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
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::abi::set_abi;
use crate::errors::Error;
use crate::expr::Folder;
use crate::preprocessing::{Preprocessor, PreprocessorOption, pad};
use crate::standard::Standard;
use crate::target::Target;
use crate::tokenising::*;
use crate::walk::Pass;
use crate::{
    air::AirGenerator, air::optimise::Optimisations, air::optimise::optimise,
    air::ssa, air::tac::TacGenerator,
};
use crate::{ast::*, parsing::Parser, semantics::*, symtab::SymTab, types::*};

#[derive(Debug, Default, Clone)]
pub struct Config {
    pub preprocess: bool,
    pub tokenise: bool,
    pub parse: bool,
    pub validate: bool,
    pub codegen: bool,
    pub no_link: bool,
    pub output_asm: bool,
    pub output_dir: Option<PathBuf>,
    pub link_to: Vec<String>,
    pub preprocessor_options: Vec<PreprocessorOption>,
    pub optimise: Optimisations,
    pub debug: bool,
    pub standard: Standard,
    pub target: Target,
    pub sysroot: Option<String>,
}

fn usage(program: &str) {
    eprintln!("Usage: {} [options] <c-file> [<c-file> ...]", program);
    eprintln!();
    eprintln!("Options:");
    eprintln!("  -E                 Only preprocess the input file(s)");
    eprintln!("  --lex              Only lex the input file(s)");
    eprintln!("  --parse            Only parse the input file(s)");
    eprintln!("  --validate         Parse and validate the input file(s)");
    eprintln!("  --codegen          Generate code and print debug output");
    eprintln!("  -S                 Produce assembly output (.s) files");
    eprintln!("  -c                 Compile only; do not link");
    eprintln!("  -g                 Include information for debuggers");
    eprintln!("  -std=<standard>    Compile c17, the default, or c23");
    eprintln!(
        "  --target=<target>  Compile for x86_64-linux-gnu, the default,"
    );
    eprintln!("                     riscv64-linux-gnu, riscv64y-none-elf or");
    eprintln!("                     riscv64y-unknown-freebsd");
    eprintln!("  --sysroot=<dir>    Use the headers and libraries in <dir>");
    eprintln!("  --optimize         Enable all of the optimisations below");
    eprintln!("  --fold-constants   Evaluate constant expressions");
    eprintln!("  --eliminate-unreachable-code");
    eprintln!("                     Remove code which can never run");
    eprintln!("  --propagate-copies Use the source of a copy in its place");
    eprintln!("  --eliminate-dead-stores");
    eprintln!("                     Remove writes which are never read");
    eprintln!("  -o <output>        Write output to <output>");
    eprintln!("  -l <library>       Link against <library>");
    eprintln!("  -D <name>[=value]  Define a macro");
    eprintln!("  -U <name>          Undefine a macro");
    eprintln!("  -I <dir>           Search <dir> for headers");
    eprintln!("  --help             Show this help message and exit");
}

#[derive(Debug, PartialEq, Clone)]
pub struct Translation {
    c_file: PathBuf,
}

fn parse_option_arg<'a>(
    args: &'a [String],
    i: &mut usize,
    prefix: &str,
) -> &'a str {
    let rest = &args[*i][prefix.len()..];
    if !rest.is_empty() {
        rest
    } else {
        *i += 1;
        if *i < args.len() {
            &args[*i]
        } else {
            eprintln!("missing argument for {}", prefix);
            std::process::exit(1);
        }
    }
}

pub fn parse_args(args: &[String]) -> (Vec<Translation>, Config) {
    let mut config = Config::default();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut i = 1;

    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-E" => config.preprocess = true,
            "-S" => config.output_asm = true,
            "-c" => config.no_link = true,
            "-g" => config.debug = true,
            "--lex" => config.tokenise = true,
            "--parse" => config.parse = true,
            "--validate" => config.validate = true,
            "--codegen" => config.codegen = true,
            "--optimize" => config.optimise = Optimisations::all(),
            "--fold-constants" => config.optimise.fold_constants = true,
            "--eliminate-unreachable-code" => {
                config.optimise.eliminate_unreachable_code = true
            }
            "--propagate-copies" => config.optimise.propagate_copies = true,
            "--eliminate-dead-stores" => {
                config.optimise.eliminate_dead_stores = true
            }
            "--help" => {
                let program = args.first().map_or("edgehammer", |s| s.as_str());
                usage(program);
                std::process::exit(0);
            }
            _ if arg.starts_with("-o") => {
                if config.output_dir.is_some() {
                    eprintln!("-o already specified");
                    std::process::exit(1);
                }
                let path = parse_option_arg(args, &mut i, "-o");
                config.output_dir = Some(PathBuf::from(path));
            }
            _ if arg.starts_with("-l") => {
                let lib = parse_option_arg(args, &mut i, "-l");
                config.link_to.push(lib.to_string());
            }
            _ if arg.starts_with("-D") => {
                let definition = parse_option_arg(args, &mut i, "-D");
                config
                    .preprocessor_options
                    .push(PreprocessorOption::Define(definition.to_string()));
            }
            _ if arg.starts_with("-U") => {
                let name = parse_option_arg(args, &mut i, "-U");
                config
                    .preprocessor_options
                    .push(PreprocessorOption::Undefine(name.to_string()));
            }
            _ if arg.starts_with("-I") => {
                let path = parse_option_arg(args, &mut i, "-I");
                config
                    .preprocessor_options
                    .push(PreprocessorOption::Directory(PathBuf::from(path)));
            }
            _ if arg.starts_with("-std=") => {
                let name = &arg["-std=".len()..];
                config.standard =
                    Standard::from_name(name).unwrap_or_else(|| {
                        eprintln!("unknown standard: {}", name);
                        std::process::exit(1);
                    });
            }
            _ if arg.starts_with("--target=") => {
                let name = &arg["--target=".len()..];
                config.target = Target::from_name(name).unwrap_or_else(|| {
                    eprintln!("unknown target: {}", name);
                    std::process::exit(1);
                });
            }
            _ if arg.starts_with("--sysroot=") => {
                let path = &arg["--sysroot=".len()..];
                config
                    .preprocessor_options
                    .push(PreprocessorOption::Sysroot(PathBuf::from(path)));
                config.sysroot = Some(path.to_string());
            }
            _ if arg.starts_with('-') => {
                eprintln!("unknown option: {}", arg);
                std::process::exit(1);
            }
            _ => files.push(PathBuf::from(arg)),
        }
        i += 1;
    }

    if files.is_empty() {
        eprintln!("no source files provided.");
        std::process::exit(1);
    }

    if config.debug && !config.target.has_debug_info() {
        eprintln!("-g isn't supported for this target yet");
        std::process::exit(1);
    }

    if config.output_dir.is_none()
        && !config.preprocess
        && !config.codegen
        && !config.output_asm
    {
        let default = if files.len() == 1 {
            let c_file = &files[0];
            let parent = c_file.parent().unwrap_or_else(|| {
                eprintln!("invalid C file path: {}", c_file.display());
                std::process::exit(1);
            });
            let stem = c_file.file_stem().unwrap_or_else(|| {
                eprintln!("invalid C file path: {}", c_file.display());
                std::process::exit(1);
            });
            if config.no_link {
                parent.join(format!("{}.o", stem.to_string_lossy()))
            } else {
                parent.join(stem)
            }
        } else {
            PathBuf::from("a.out")
        };
        config.output_dir = Some(default);
    }

    let translations = files
        .into_iter()
        .map(|c_file| Translation { c_file })
        .collect();
    (translations, config)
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
            Err(e) => {
                eprintln!("failed to create {}: {}", dir.display(), e);
                std::process::exit(1);
            }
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
                    eprintln!("failed to read {}: {}", c_file.display(), e);
                    std::process::exit(1);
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
    let mut passes = ((TypeAnnotator::new(), Analyser::new()), Folder::new());
    if let Err(e) = passes.walk_roots(stage) {
        source.fail(&[e]);
    }

    let ((annotator, _), _) = passes;
    if let Err(e) = annotator.verify_decls(stage) {
        source.fail(&[e]);
    }
}

// Prints the preprocessed files, or writes them to the output file.
fn preprocess_only(translations: &[Translation], config: &Config) {
    let mut output = String::new();

    for translation in translations {
        output.push_str(&Source::load(&translation.c_file, config).text);
    }

    let written = match &config.output_dir {
        Some(path) => fs::write(path, output),
        None => std::io::stdout().write_all(output.as_bytes()),
    };
    if let Err(e) = written {
        eprintln!("failed to write the output: {}", e);
        std::process::exit(1);
    }
}

fn tokenise(translations: &[Translation], config: &Config) {
    for translation in translations {
        let source = Source::load_for_tokeniser(&translation.c_file, config);
        let mut tokeniser =
            Tokeniser::new(&source.text).with_standard(config.standard);
        let mut nr_tokens: usize = 0;
        for tok in &mut tokeniser {
            if let Err(e) = tok {
                source.fail(&[e]);
            }
            nr_tokens += 1;
        }
        println!("{} tokens", nr_tokens);
    }
}

fn parse(translations: &[Translation], config: &Config) {
    for translation in translations {
        let source = Source::load_for_tokeniser(&translation.c_file, config);
        let mut stage = parse_source(&source, config.standard);
        if config.validate {
            verify(&mut stage, &source);
        }
    }
}

fn codegen(translations: &[Translation], config: &Config) {
    let debug = config.codegen;
    let emit_asm = config.output_asm;
    let emit = emit_asm || config.output_dir.is_some();
    let mut mirs = Vec::new();

    for translation in translations {
        let source = Source::load_for_tokeniser(&translation.c_file, config);
        let mut stage = parse_source(&source, config.standard);
        verify(&mut stage, &source);

        let mut irgen = TacGenerator::new();
        if config.debug {
            irgen = irgen.with_debug_info(&source.preprocessor);
        }
        let mut ir = irgen.lower(stage);
        ssa::build(&mut ir);
        optimise(&mut ir, &config.optimise);
        if debug {
            println!("Tac: {:#?}", ir);
        }

        let mir = config.target.generate(ir);
        if debug {
            println!("Mir: {:#?}", mir);
        }

        if emit {
            mirs.push((&translation.c_file, mir));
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

    let assembled = match &config.output_dir {
        Some(output) => {
            let link = !config.no_link;
            assemble_cc(&s_files, output.to_str().unwrap(), link, config)
        }
        None => true,
    };

    if let Some(temp_dir) = temp_dir {
        let _ = fs::remove_dir_all(temp_dir);
    }

    if !assembled {
        std::process::exit(1);
    }
}

fn assemble_cc(
    s_files: &[String],
    output: &str,
    link: bool,
    config: &Config,
) -> bool {
    let (linker, options) = config.target.linker();
    let mut cmd = Command::new(linker);

    if !link {
        cmd.arg("-c");
    }

    cmd.args(s_files).args(options).arg("-o").arg(output);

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

pub fn run(translations: &[Translation], config: &Config) {
    set_abi(config.target.abi());

    if config.preprocess {
        preprocess_only(translations, config);
    } else if config.codegen {
        codegen(translations, config);
    } else if config.validate || config.parse {
        parse(translations, config);
    } else if config.tokenise {
        tokenise(translations, config);
    } else {
        codegen(translations, config);
    }
}
