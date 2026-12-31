//! IbnKabed build: `photal-cli guide`, the guide to working with Photal from the command line, for people and for AI assistants.
//! The pages are `docs/guide/*.md`, carried inside the program so nothing but the program itself is needed.

use std::io::Write;

use clap::{Args, ValueEnum};

use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum Topic {
    /// Which command for which task, and how to work
    Start,
    /// App icons and marks, with a whole example
    Icons,
    /// `design`: the whole spec, with examples
    Design,
    /// `montage`: the whole timeline spec, with examples
    Montage,
}

/// How to work with Photal from the command line: the commands by task, with ready examples
#[derive(Args)]
pub(crate) struct GuideArgs {
    #[arg(value_enum, default_value_t = Topic::Start)]
    pub(crate) topic: Topic,
}

fn page(topic: Topic) -> &'static str {
    match topic {
        Topic::Start => include_str!("../../../docs/guide/start.md"),
        Topic::Icons => include_str!("../../../docs/guide/icons.md"),
        Topic::Design => include_str!("../../../docs/guide/design.md"),
        Topic::Montage => include_str!("../../../docs/guide/montage.md"),
    }
}

pub(crate) fn guide(a: &GuideArgs, out: &mut dyn Write) -> Result {
    writeln!(out, "{}", page(a.topic).trim_end())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory as _;

    /// Every command the first page's table names is one the program has.
    #[test]
    fn the_guide_names_real_commands() {
        let cli = crate::args::Cli::command();
        let names: Vec<&str> = cli.get_subcommands().map(clap::Command::get_name).collect();
        let table = page(Topic::Start).lines().filter(|l| l.starts_with("| ") && !l.starts_with("| You"));
        let mut seen = 0;
        for cell in table.filter_map(|l| l.trim_end_matches(" |").rsplit("| ").next()) {
            for quoted in cell.split('`').skip(1).step_by(2) {
                let name = quoted.split(' ').next().unwrap_or_default();
                assert!(names.contains(&name), "`{name}` is not a command");
                seen += 1;
            }
        }
        assert!(seen > 20, "{seen}");
        for topic in Topic::value_variants() {
            assert!(page(*topic).len() > 1500, "{topic:?}");
        }
    }
}
