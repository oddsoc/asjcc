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
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::errors::{report_error, report_errors};
use crate::expr::Folder;
use crate::preprocessing::*;
use crate::tokenising::*;
use crate::walk::Pass;
use crate::{
    air::AirGenerator, air::optimise::Optimisations, air::optimise::optimise,
    air::tac::TacGenerator, asm::x86_64::linux::asm, mir::MirGenerator,
    mir::abi::set_abi, mir::x86_64::sysv::SysvAbi,
    mir::x86_64::sysv::mir::MirGenerator as Codegen,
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
    pub preprocessor_args: Vec<String>,
    pub optimise: Optimisations,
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
            _ if ["-D", "-U", "-I"].iter().any(|o| arg.starts_with(o)) => {
                let option = &arg[..2];
                let value = parse_option_arg(args, &mut i, option);
                config.preprocessor_args.push(option.to_string());
                config.preprocessor_args.push(value.to_string());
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

fn load_source(c_file: &PathBuf, config: &Config) -> String {
    // Continued lines have already been joined, so a backslash which is still at
    // the end of one is an error.
    decode(preprocess_cc(c_file, config)).unwrap()
}

fn parse_source<'src>(
    text: &'src str,
    c_file: &PathBuf,
) -> Option<AstStage<'src>> {
    let mut symtab = SymTab::new();
    let (arena, ast) = match Parser::new(text, &mut symtab) {
        Ok(mut parser) => match parser.parse() {
            Ok(result) => result,
            Err(errors) => {
                let filename = c_file.file_name().unwrap().to_str().unwrap();
                report_errors(&errors, text, filename);
                std::process::exit(1);
            }
        },
        Err(e) => {
            let filename = c_file.file_name().unwrap().to_str().unwrap();
            report_error(&e, text, filename);
            std::process::exit(1);
        }
    };
    Some(AstStage {
        arena,
        root: ast,
        symtab,
    })
}

fn verify(stage: &mut AstStage, filename: &str) {
    let mut passes = ((TypeAnnotator::new(), Analyser::new()), Folder::new());
    if let Err(e) = passes.walk_roots(stage) {
        report_error(&e, stage.arena.source, filename);
        std::process::exit(1);
    }

    let ((annotator, _), _) = passes;
    if let Err(e) = annotator.verify_decls(stage) {
        report_error(&e, stage.arena.source, filename);
        std::process::exit(1);
    }
}

// Prints the preprocessed files, or writes them to the output file.
fn preprocess_only(translations: &[Translation], config: &Config) {
    let mut output = String::new();

    for translation in translations {
        let path = &translation.c_file;
        let mut preprocessor = Preprocessor::new();
        let result = match preprocessor.add_options(&config.preprocessor_args) {
            Ok(()) => preprocessor.run(path).unwrap_or_else(|e| {
                eprintln!("failed to read {}: {}", path.display(), e);
                std::process::exit(1);
            }),
            Err(failure) => Err(failure),
        };
        match result {
            Ok(text) => output.push_str(&text),
            Err(failure) => {
                preprocessor.report(&failure);
                std::process::exit(1);
            }
        }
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
        let text = load_source(&translation.c_file, config);
        let mut tokeniser = Tokeniser::new(&text);
        let mut nr_tokens: usize = 0;
        for tok in &mut tokeniser {
            if let Err(e) = tok {
                let filename =
                    translation.c_file.file_name().unwrap().to_str().unwrap();
                report_error(&e, &text, filename);
                std::process::exit(1);
            }
            nr_tokens += 1;
        }
        println!("{} tokens", nr_tokens);
    }
}

fn parse(translations: &[Translation], config: &Config) {
    let validate = config.validate;
    for translation in translations {
        let text = load_source(&translation.c_file, config);
        if let Some(mut stage) = parse_source(&text, &translation.c_file)
            && validate
        {
            let filename =
                translation.c_file.file_name().unwrap().to_str().unwrap();
            verify(&mut stage, filename);
        }
    }
}

fn codegen(translations: &[Translation], config: &Config) {
    let debug = config.codegen;
    let emit_asm = config.output_asm;
    let emit = emit_asm || config.output_dir.is_some();
    let mut mirs = Vec::new();

    for translation in translations {
        let text = load_source(&translation.c_file, config);
        let Some(mut stage) = parse_source(&text, &translation.c_file) else {
            continue;
        };
        let filename =
            translation.c_file.file_name().unwrap().to_str().unwrap();
        verify(&mut stage, filename);

        let mut irgen = TacGenerator::new();
        let mut ir = irgen.lower(stage);
        optimise(&mut ir, &config.optimise);
        if debug {
            println!("Tac: {:#?}", ir);
        }

        let mut codegen = Codegen::new();
        let mir = codegen.lower(ir);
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
        asm::emit(&s_file, mir);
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

// System headers use plain C if they don't see a compiler which has the GNU
// extensions. Without __TINYC__ they would also remove every attribute.
const PREDEFINES: [&str; 6] = [
    "-U__GNUC__",
    "-U__SIZEOF_INT128__",
    "-D__TINYC__",
    "-D__STDC_NO_ATOMICS__",
    "-D__STDC_NO_COMPLEX__",
    "-D__STDC_NO_VLA__",
];

fn preprocess_cc(c_file: &PathBuf, config: &Config) -> Vec<u8> {
    let output = Command::new("cc")
        .args(["-E", "-std=c17"])
        .args(PREDEFINES)
        .args(&config.preprocessor_args)
        .arg(c_file)
        .stderr(Stdio::inherit())
        .output()
        .unwrap_or_else(|_| {
            panic!("failed to preprocess {}", c_file.display())
        });

    if !output.status.success() {
        std::process::exit(1);
    }

    output.stdout
}

fn assemble_cc(
    s_files: &[String],
    output: &str,
    link: bool,
    config: &Config,
) -> bool {
    let mut cmd = Command::new("cc");

    if !link {
        cmd.arg("-c");
    }

    cmd.args(s_files).arg("-no-pie").arg("-o").arg(output);

    for lib in &config.link_to {
        cmd.arg(format!("-l{}", lib));
    }

    match cmd.status() {
        Ok(status) => status.success(),
        Err(e) => {
            eprintln!("failed to run cc: {}", e);
            false
        }
    }
}

pub fn run(translations: &[Translation], config: &Config) {
    set_abi(&SysvAbi);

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
