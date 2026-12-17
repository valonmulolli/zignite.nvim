use super::types::ResolvedRunner;
#[cfg(unix)]
use crate::paths::quote_shell_arg;
use crate::paths::{basename, dirname, extension, file_name_without_extension};

pub fn materialize_runner(runner: &mut ResolvedRunner, path: &str) -> Result<(), String> {
    if let Some(cwd) = runner.cwd.take() {
        runner.cwd = Some(substitute(&cwd, path, false, None));
    }
    let cwd_hint = runner.cwd.clone();
    if let Some(cleanup) = runner.cleanup_command.take() {
        runner.cleanup_command = Some(substitute(&cleanup, path, true, cwd_hint.as_deref()));
    }
    if let Some(command) = runner.command.take() {
        let command = substitute(&command, path, true, cwd_hint.as_deref());
        if is_reserved_argv_command(&command) {
            return Err("ReservedRunResolveArgvCommand".to_owned());
        }
        runner.argv = tokenize_command(&command)?;
        runner.command = Some(command);
    } else {
        runner.argv = runner
            .argv
            .iter()
            .map(|arg| substitute(arg, path, false, None))
            .collect();
    }
    Ok(())
}

pub fn substitute_variables_raw(value: &str, path: &str) -> String {
    substitute(value, path, false, None)
}

pub fn substitute_variables_shell(value: &str, path: &str) -> String {
    substitute(value, path, true, None)
}

pub fn tokenize_command(command: &str) -> Result<Vec<String>, String> {
    tokenize_command_for_platform(command, cfg!(windows))
}

fn tokenize_command_for_platform(command: &str, windows: bool) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    for character in command.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        if !windows && character == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if character == active {
                quote = None;
            } else {
                current.push(character);
            }
            continue;
        }
        if windows {
            match character {
                '"' => quote = Some(character),
                value if value.is_whitespace() => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                value => current.push(value),
            }
            continue;
        }
        match character {
            '\'' | '"' => quote = Some(character),
            value if value.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            value => current.push(value),
        }
    }
    if escaped || quote.is_some() {
        return Err("UnterminatedCommandQuote".to_owned());
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}

pub(crate) fn first_external_program(command: &str) -> Option<String> {
    first_external_program_for_platform(command, cfg!(windows))
}

fn first_external_program_for_platform(command: &str, windows: bool) -> Option<String> {
    let tokens = tokenize_command_for_platform(command, windows).ok()?;
    let mut at_segment_start = true;
    for token in tokens {
        if matches!(token.as_str(), "&&" | "||" | ";" | "|" | "&") {
            at_segment_start = true;
            continue;
        }
        if !at_segment_start {
            continue;
        }
        if is_environment_assignment(&token) {
            continue;
        }
        at_segment_start = false;
        if is_shell_builtin(&token) {
            continue;
        }
        return Some(token);
    }
    None
}

pub(crate) fn requires_shell(command: &str, argv: &[String]) -> bool {
    let mut quote = None;
    let mut escaped = false;
    let mut token_start = true;
    for character in command.chars() {
        if escaped {
            escaped = false;
            token_start = false;
            continue;
        }
        if let Some(active) = quote {
            if active == '\'' {
                if character == active {
                    quote = None;
                }
                continue;
            }
            if character == '\\' {
                escaped = true;
            } else if character == active {
                quote = None;
            } else if matches!(character, '$' | '`') {
                return true;
            }
            continue;
        }
        match character {
            '\\' => escaped = true,
            '\'' | '"' => quote = Some(character),
            '&' | '|' | ';' | '<' | '>' | '`' | '$' | '*' | '?' | '[' | ']' | '(' | ')' | '{'
            | '}' => return true,
            '%' if cfg!(windows) => return true,
            '~' if token_start => return true,
            '#' if token_start => return true,
            value if value.is_whitespace() => token_start = true,
            _ => token_start = false,
        }
    }

    let assignment_count = argv
        .iter()
        .take_while(|token| is_environment_assignment(token))
        .count();
    assignment_count > 0
        || argv.first().is_some_and(|token| {
            is_shell_context_builtin(token) || (cfg!(windows) && is_shell_builtin(token))
        })
}

pub(crate) fn can_execute_directly(
    command: &str,
    argv: &[String],
    cwd: Option<&std::path::Path>,
) -> bool {
    if requires_shell(command, argv) {
        return false;
    }
    #[cfg(windows)]
    if argv
        .first()
        .is_some_and(|program| crate::tool::is_batch_program(program, cwd))
    {
        return false;
    }
    let _ = cwd;
    true
}

fn is_environment_assignment(value: &str) -> bool {
    let Some((name, _)) = value.split_once('=') else {
        return false;
    };
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

fn is_shell_context_builtin(command: &str) -> bool {
    #[cfg(windows)]
    {
        matches!(command, "call" | "cd" | "set" | "setlocal" | "endlocal")
    }
    #[cfg(not(windows))]
    {
        matches!(
            command,
            "." | "alias"
                | "cd"
                | "declare"
                | "eval"
                | "exec"
                | "export"
                | "exit"
                | "local"
                | "read"
                | "return"
                | "set"
                | "shift"
                | "source"
                | "ulimit"
                | "umask"
                | "unalias"
                | "unset"
                | "wait"
        )
    }
}

fn is_shell_builtin(command: &str) -> bool {
    #[cfg(windows)]
    {
        return matches!(
            command,
            "call"
                | "cd"
                | "chcp"
                | "cls"
                | "color"
                | "copy"
                | "del"
                | "dir"
                | "echo"
                | "endlocal"
                | "erase"
                | "exit"
                | "for"
                | "goto"
                | "if"
                | "md"
                | "mkdir"
                | "move"
                | "path"
                | "pause"
                | "prompt"
                | "rd"
                | "ren"
                | "rmdir"
                | "set"
                | "setlocal"
                | "shift"
                | "start"
                | "title"
                | "type"
                | "ver"
                | "vol"
        );
    }
    #[cfg(not(windows))]
    {
        matches!(
            command,
            "." | "["
                | ":"
                | "alias"
                | "cd"
                | "declare"
                | "echo"
                | "eval"
                | "exec"
                | "exit"
                | "export"
                | "false"
                | "local"
                | "printf"
                | "pwd"
                | "read"
                | "return"
                | "set"
                | "shift"
                | "source"
                | "test"
                | "true"
                | "type"
                | "ulimit"
                | "umask"
                | "unalias"
                | "unset"
                | "wait"
        )
    }
}

fn substitute(value: &str, path: &str, shell: bool, cwd_hint: Option<&str>) -> String {
    let dir = dirname(path);
    let root = cwd_hint.unwrap_or(dir);

    let mut output = String::with_capacity(value.len());
    let mut quote = None;
    let mut index = 0;
    while index < value.len() {
        let character = value[index..]
            .chars()
            .next()
            .expect("index always points at a character boundary");
        if shell && character == '\\' {
            output.push(character);
            index += character.len_utf8();
            if index < value.len() {
                let escaped = value[index..]
                    .chars()
                    .next()
                    .expect("index always points at a character boundary");
                output.push(escaped);
                index += escaped.len_utf8();
            }
            continue;
        }
        if character == '%' && value[index + character.len_utf8()..].starts_with('%') {
            output.push('%');
            index += character.len_utf8() + 1;
            continue;
        }
        if character != '$' {
            output.push(character);
            if shell {
                if let Some(active) = quote {
                    if character == active {
                        quote = None;
                    }
                } else if character == '\'' || character == '"' {
                    quote = Some(character);
                }
            }
            index += character.len_utf8();
            continue;
        }

        let name_start = index + 1;
        let mut end = name_start;
        while end < value.len()
            && (value.as_bytes()[end].is_ascii_alphanumeric() || value.as_bytes()[end] == b'_')
        {
            end += 1;
        }
        if end == name_start {
            output.push('$');
            index += 1;
            continue;
        }

        let name = &value[name_start..end];
        let replacement = if name == "dir" {
            Some(dir)
        } else if name == "file" {
            Some(path)
        } else if name == "fileName" {
            Some(basename(path))
        } else if name == "fileNameWithoutExt" {
            Some(file_name_without_extension(path))
        } else if name == "fileExt" {
            Some(extension(path))
        } else if name == "dirName" {
            Some(basename(root))
        } else {
            None
        };

        if let Some(replacement) = replacement {
            if shell {
                append_shell_value(&mut output, replacement, quote);
            } else {
                output.push_str(replacement);
            }
        } else {
            output.push_str(&value[index..end]);
        }
        index = end;
    }
    output
}

fn append_shell_value(output: &mut String, value: &str, quote: Option<char>) {
    #[cfg(unix)]
    {
        match quote {
            Some('\'') => output.push_str(&value.replace('\'', "'\"'\"'")),
            Some('"') => {
                for character in value.chars() {
                    if matches!(character, '\\' | '"' | '$' | '`') {
                        output.push('\\');
                    }
                    output.push(character);
                }
            }
            None => output.push_str(&quote_shell_arg(value)),
            _ => unreachable!(),
        }
    }
    #[cfg(windows)]
    {
        if quote == Some('"') {
            for character in value.chars() {
                if character == '"' {
                    output.push_str("^\"");
                } else if character == '\\' {
                    output.push('/');
                } else {
                    output.push(character);
                }
            }
        } else {
            output.push('"');
            for character in value.chars() {
                if character == '"' {
                    output.push_str("^\"");
                } else if character == '\\' {
                    output.push('/');
                } else {
                    output.push(character);
                }
            }
            output.push('"');
        }
    }
}

fn is_reserved_argv_command(command: &str) -> bool {
    let trimmed = command.trim_start();
    trimmed == "--argv" || trimmed.starts_with("--argv ") || trimmed.starts_with("--argv\t")
}

#[cfg(test)]
mod tests {
    use super::{
        first_external_program, first_external_program_for_platform, requires_shell,
        tokenize_command, tokenize_command_for_platform,
    };

    #[test]
    fn executable_lookup_skips_shell_builtins_and_checks_later_commands() {
        assert_eq!(
            first_external_program("cd /tmp && echo ready && cargo test"),
            Some("cargo".to_owned())
        );
        assert_eq!(first_external_program("echo ready"), None);
        assert_eq!(
            first_external_program("cargo test"),
            Some("cargo".to_owned())
        );
    }

    #[test]
    fn shell_detection_preserves_expansion_globs_and_assignments() {
        for command in [
            "printf '%s' \"$HOME\"",
            "gcc *.c",
            "CC=clang make",
            "echo $(pwd)",
        ] {
            let argv = tokenize_command(command).expect("valid command");
            assert!(
                requires_shell(command, &argv),
                "expected shell for {command}"
            );
        }
        let command = "cd /tmp";
        let argv = tokenize_command(command).expect("valid command");
        assert!(requires_shell(command, &argv));

        let command = "zig run '/tmp/main file.zig'";
        let argv = tokenize_command(command).expect("valid command");
        assert!(!requires_shell(command, &argv));
    }

    #[test]
    fn executable_lookup_skips_environment_assignments() {
        assert_eq!(
            first_external_program("CC=clang make build"),
            Some("make".to_owned())
        );
    }

    #[test]
    fn windows_executable_lookup_preserves_absolute_path_separators() {
        let command = r#""C:\Program Files\LLVM\bin\clang.exe" -c source.c"#;
        assert_eq!(
            first_external_program_for_platform(command, true),
            Some(r#"C:\Program Files\LLVM\bin\clang.exe"#.to_owned())
        );
        assert_eq!(
            tokenize_command_for_platform(command, true).expect("Windows command parses"),
            vec![r#"C:\Program Files\LLVM\bin\clang.exe"#, "-c", "source.c"]
        );
    }
}
