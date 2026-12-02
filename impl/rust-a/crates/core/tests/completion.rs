//! Tab completion: `commands.md` §18 tests 121-134 and 64, `tuning.md` test 37.

mod common;
use common::{App, TempDir};
use maqam_core::app::Msg;
use maqam_core::complete::{complete, Completion};

fn tab(a: &App, input: &str) -> Completion {
    complete(&a.core, input, a.dir.path())
}

fn becomes(a: &App, input: &str, want: &str) {
    let c = tab(a, input);
    assert_eq!(c.input.as_deref(), Some(want), "{:?}", input);
    assert_eq!(c.message, Msg::Cleared, "{:?}", input);
}

fn hint(a: &App, input: &str, msg: &str) {
    let c = tab(a, input);
    assert_eq!(c.input, None, "{:?}", input);
    assert_eq!(c.message, Msg::Set(msg.to_string()), "{:?}", input);
}

#[test]
fn commands_t121_to_t130_metadata() {
    let a = App::new();
    becomes(&a, "vcf", "vcf cut ");
    becomes(&a, "vcf m", "vcf all cut ");
    becomes(&a, "vcf mic", "vcf mic cut ");
    becomes(&a, "vcf kanun wave ", "vcf kanun wave sin ");
    hint(&a, "vcf kanun cut ", "vcf cut <10..22000 Hz|+n|-n|+nt>");
    becomes(&a, "sym mic ", "sym mic decay ");
    becomes(&a, "sym decay 0.999 ", "sym decay 0.999 drive ");
    becomes(&a, "nam ", "nam load ");
    hint(&a, "nam gain ", "nam gain <0..100|+n|-n|+nt>");
    becomes(&a, "i 3 tanbura", "i 3 sym decay ");
}

#[test]
fn commands_12_3_examples() {
    let a = App::new();
    becomes(&a, "vcf s", "vcf bass cut ");
    becomes(&a, "vcf w", "vcf wave ");
    becomes(&a, "filter", "vcf cut ");
    becomes(&a, "sym", "sym decay ");
    becomes(&a, "tanbura", "sym decay ");
    becomes(&a, "sym m", "sym all decay ");
    becomes(&a, "sym decay 0.999 drive 2 amount 1 ", "sym decay 0.999 drive 2 amount 1 up ");
    becomes(&a, "sym decay 0.999 drive 2 amount 1 up ", "sym decay 0.999 drive 2 amount 1 up unison ");
    becomes(&a, "nam g", "nam gain ");
    becomes(&a, "edit 2 vcf k", "edit 2 vcf kanun cut ");
    hint(&a, "sym decay ", "sym decay <0.9..0.99999|+n|-n|+nt>");
    hint(&a, "nam load ", "nam load <value name/path/url|+n|-n|+nt>");
    hint(&a, "cut", "vcf cut <10..22000 Hz|+n|-n|+nt>");
    hint(&a, "res", "vcf res <0..0.98|+n|-n|+nt>");
    // completion keeps name=value tokens
    becomes(&a, "vcf kanun cut=100 res 0.5 ", "vcf kanun cut=100 res 0.5 drive ");
    hint(&a, "vcf kanun cut=100 ", "vcf cut <10..22000 Hz|+n|-n|+nt>");
}

#[test]
fn commands_t131_and_tuning_t37_phrase() {
    let mut a = App::new();
    a.run("d bayati 332");
    becomes(&a, "c", "c rast 332");
    let mut a = App::new();
    a.run("d bayati 4444 r2");
    becomes(&a, "c", "c rast 4444 r2");
    becomes(&a, "  c ", "  c rast 4444 r2");
    let mut a = App::new();
    a.run("d hijaz 4444");
    let c = tab(&a, "c");
    assert_eq!(c, Completion { input: None, message: Msg::Unchanged });
    let mut a = App::new();
    a.run("d minor 332");
    becomes(&a, "f", "f major 332");
    let mut a = App::new();
    a.run("d bayati");
    assert_eq!(tab(&a, "c").input, None);
}

#[test]
fn commands_t132_and_t64_edit() {
    let a = App::new();
    hint(&a, "edit 9", "✗ no phrase id 9");
    hint(&a, "edit -1", "✗ no phrase id -1");
    let mut a = App::new();
    a.run("d bayati 4");
    becomes(&a, "edit 0", "edit 0 d bayati 4 r4");
    becomes(&a, "  edit -1", "edit -1 d bayati 4 r4");
}

#[test]
fn commands_t133_t134_session_paths() {
    let a = App::new();
    let empty = TempDir::new("cmp-empty");
    let c = complete(&a.core, "load x", empty.path());
    assert_eq!(c, Completion { input: None, message: Msg::Set("✗ no .mq matches".into()) });
    let two = TempDir::new("cmp-two");
    std::fs::write(two.file("a1.mq"), "").unwrap();
    std::fs::write(two.file("a2.mq"), "").unwrap();
    let c = complete(&a.core, "save a", two.path());
    assert_eq!(c, Completion { input: None, message: Msg::Set("save: a1.mq  a2.mq".into()) });
    let one = TempDir::new("cmp-one");
    std::fs::write(one.file("abc.mq"), "").unwrap();
    let c = complete(&a.core, "load a", one.path());
    assert_eq!(c, Completion { input: Some("load abc.mq".into()), message: Msg::Cleared });
    let c = complete(&a.core, "load", one.path());
    assert_eq!(c, Completion { input: Some("load abc.mq".into()), message: Msg::Cleared });
    // recursive search for load, skipping dot directories and target
    let tree = TempDir::new("cmp-tree");
    std::fs::create_dir_all(tree.file("patches")).unwrap();
    std::fs::create_dir_all(tree.file(".git")).unwrap();
    std::fs::create_dir_all(tree.file("target")).unwrap();
    std::fs::write(tree.file("patches/bayati.mq"), "").unwrap();
    std::fs::write(tree.file("patches/bassbayati.mq"), "").unwrap();
    std::fs::write(tree.file(".git/b.mq"), "").unwrap();
    std::fs::write(tree.file("target/b.mq"), "").unwrap();
    std::fs::write(tree.file("patches/.mq"), "").unwrap();
    let c = complete(&a.core, "load ba", tree.path());
    assert_eq!(c, Completion { input: None, message: Msg::Set("load: patches/bassbayati.mq  patches/bayati.mq".into()) });
    std::fs::write(tree.file("patches/bayati2.mq"), "").unwrap();
    let c = complete(&a.core, "load bay", tree.path());
    assert_eq!(c.input.as_deref(), Some("load bayati"));
    std::fs::remove_file(tree.file("patches/bayati2.mq")).unwrap();
    let c = complete(&a.core, "load bay", tree.path());
    assert_eq!(c, Completion { input: Some("load patches/bayati.mq".into()), message: Msg::Cleared });
    let c = complete(&a.core, "save patches/ba", tree.path());
    assert_eq!(c.message, Msg::Set("save: patches/bassbayati.mq  patches/bayati.mq".into()));
    let c = complete(&a.core, "load patches/", tree.path());
    assert_eq!(c.message, Msg::Set("✗ no .mq matches".into()));
}
