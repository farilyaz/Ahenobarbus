//! `aheno completions zsh`: what the Tab key offers. Homebrew installs it by itself.
use crate::help::COMMANDS;

/// What can follow a command.
const AFTER: &[(&str, &str)] = &[
    ("status", "--json"),
    ("check", "--json"),
    ("log", "--today --share"),
    ("mode", "safe strict"),
    ("apps", "allow forbid"),
    ("install", "--watch --cpu-cap --max-agents --agents-only --no-notify"),
    ("help", "all agents options"),
    ("completions", "zsh bash fish"),
];

/// Only agents call `hook`.
fn commands() -> String {
    COMMANDS.iter().filter(|c| **c != "hook").copied().collect::<Vec<_>>().join(" ")
}

pub fn script(shell: &str) -> Option<String> {
    let all = commands();
    let each = |line: &dyn Fn(&str, &str) -> String| AFTER.iter().map(|(c, words)| line(c, words)).collect::<String>();
    Some(match shell {
        "zsh" => format!(
            r#"#compdef aheno
_aheno() {{
  if (( CURRENT == 2 )); then
    compadd -- {all}
    return
  fi
  case "$words[2]" in
{}    run) shift words; (( CURRENT-- )); _normal ;;
  esac
}}
if [ "$funcstack[1]" = "_aheno" ]; then _aheno "$@"; else compdef _aheno aheno; fi
"#,
            each(&|c, words| format!("    {c}) compadd -- {words} ;;\n"))
        ),
        "bash" => format!(
            r#"_aheno() {{
  local words=""
  if [ "$COMP_CWORD" -eq 1 ]; then
    words="{all}"
  else
    case "${{COMP_WORDS[1]}}" in
{}    esac
  fi
  COMPREPLY=($(compgen -W "$words" -- "${{COMP_WORDS[COMP_CWORD]}}"))
}}
complete -o default -F _aheno aheno
"#,
            each(&|c, words| format!("      {c}) words=\"{words}\" ;;\n"))
        ),
        "fish" => format!(
            "complete -c aheno -f -n __fish_use_subcommand -a '{all}'\n{}",
            each(&|c, words| format!("complete -c aheno -f -n '__fish_seen_subcommand_from {c}' -a '{words}'\n"))
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shell_offers_every_command_and_the_options_exist() {
        for shell in ["zsh", "bash", "fish"] {
            let text = script(shell).unwrap();
            assert!(COMMANDS.iter().filter(|c| **c != "hook").all(|c| text.contains(c)), "{shell}");
        }
        assert!(script("tcsh").is_none());
        let help = format!("{}{}", crate::help::ALL, crate::help::OPTIONS);
        for (command, words) in AFTER {
            assert!(COMMANDS.contains(command));
            assert!(words.split(' ').all(|w| help.contains(w)), "{command}");
        }
    }
}
