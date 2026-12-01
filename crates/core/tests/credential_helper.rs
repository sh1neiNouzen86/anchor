//! The git credential helper end to end, without touching the real OS credential store:
//! an in-memory store stands in for it, and keys on the host `down.example` behave like an
//! unreachable Secret Service (no D-Bus session, locked keyring).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, Once};

use anchor_core::credential;
use anchor_core::model::{Account, Forge};
use anchor_core::store::{self, RouteWhy, SecretState, Store};
use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi};

static SECRETS: Mutex<Option<HashMap<String, Vec<u8>>>> = Mutex::new(None);
static INIT: Once = Once::new();

struct Mem {
    key: String,
}

fn down(key: &str) -> bool {
    key.starts_with("down.example/")
}

fn unreachable() -> keyring::Error {
    keyring::Error::NoStorageAccess(
        "no D-Bus session: org.freedesktop.secrets was not provided".into(),
    )
}

impl CredentialApi for Mem {
    fn set_secret(&self, secret: &[u8]) -> keyring::Result<()> {
        if down(&self.key) {
            return Err(unreachable());
        }
        SECRETS
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .insert(self.key.clone(), secret.to_vec());
        Ok(())
    }
    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        if down(&self.key) {
            return Err(unreachable());
        }
        SECRETS
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|m| m.get(&self.key).cloned())
            .ok_or(keyring::Error::NoEntry)
    }
    fn delete_credential(&self) -> keyring::Result<()> {
        SECRETS
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|m| m.remove(&self.key))
            .map(|_| ())
            .ok_or(keyring::Error::NoEntry)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct MemBuilder;

impl CredentialBuilderApi for MemBuilder {
    fn build(
        &self,
        _target: Option<&str>,
        _service: &str,
        user: &str,
    ) -> keyring::Result<Box<Credential>> {
        Ok(Box::new(Mem {
            key: user.to_string(),
        }))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn init() {
    INIT.call_once(|| keyring::set_default_credential_builder(Box::new(MemBuilder)));
}

fn acct(host: &str, user: &str, default: bool) -> Account {
    let mut a = Account::new(Forge::GitHub, host, user);
    a.default = default;
    a
}

/// github.com holds two accounts, TuanKietTran is the default; both have a token.
fn two_account_store() -> Store {
    init();
    let s = Store {
        path: "unused".into(),
        accounts: vec![
            acct("github.com", "sh1neiNouzen86", false),
            acct("github.com", "TuanKietTran", true),
        ],
    };
    store::set_secret("github.com/sh1neiNouzen86", "tok-shinei").unwrap();
    store::set_secret("github.com/TuanKietTran", "tok-tuan").unwrap();
    s
}

fn ask(action: &str, request: &str, store: &mut Store) -> anyhow::Result<String> {
    let mut out = Vec::new();
    credential::handle(action, request.as_bytes(), &mut out, store)?;
    Ok(String::from_utf8(out).unwrap())
}

fn field<'a>(answer: &'a str, name: &str) -> Option<&'a str> {
    answer
        .lines()
        .find_map(|l| l.strip_prefix(&format!("{name}=")))
}

#[test]
fn get_routes_each_owner_to_its_own_account() {
    let mut s = two_account_store();
    let a = ask(
        "get",
        "protocol=https\nhost=github.com\npath=TuanKietTran/agent-toolkit.git\n\n",
        &mut s,
    )
    .unwrap();
    assert_eq!(
        (field(&a, "username"), field(&a, "password")),
        (Some("TuanKietTran"), Some("tok-tuan"))
    );
    let b = ask(
        "get",
        "protocol=https\nhost=github.com\npath=sh1neiNouzen86/anchor.git\n\n",
        &mut s,
    )
    .unwrap();
    assert_eq!(
        (field(&b, "username"), field(&b, "password")),
        (Some("sh1neiNouzen86"), Some("tok-shinei"))
    );
}

#[test]
fn unmapped_owner_and_missing_path_use_the_default_account() {
    let mut s = two_account_store();
    let stranger = ask(
        "get",
        "protocol=https\nhost=github.com\npath=someone-else/repo.git\n\n",
        &mut s,
    )
    .unwrap();
    assert_eq!(field(&stranger, "username"), Some("TuanKietTran"));
    let no_path = ask("get", "protocol=https\nhost=github.com\n\n", &mut s).unwrap();
    assert_eq!(field(&no_path, "username"), Some("TuanKietTran"));
}

#[test]
fn owners_mapping_sends_an_org_to_the_chosen_account() {
    let mut s = two_account_store();
    s.accounts[0].owners = vec!["acme-corp".into()];
    let a = ask(
        "get",
        "protocol=https\nhost=github.com\npath=acme-corp/app.git\n\n",
        &mut s,
    )
    .unwrap();
    assert_eq!(
        (field(&a, "username"), field(&a, "password")),
        (Some("sh1neiNouzen86"), Some("tok-shinei"))
    );
}

#[test]
fn git_named_user_overrides_routing_and_unknown_user_gets_no_answer() {
    let mut s = two_account_store();
    let named = ask(
        "get",
        "protocol=https\nhost=github.com\nusername=sh1neiNouzen86\npath=TuanKietTran/x.git\n\n",
        &mut s,
    )
    .unwrap();
    assert_eq!(field(&named, "username"), Some("sh1neiNouzen86"));
    let unknown = ask(
        "get",
        "protocol=https\nhost=github.com\nusername=nobody\npath=TuanKietTran/x.git\n\n",
        &mut s,
    )
    .unwrap();
    assert!(unknown.is_empty());
}

#[test]
fn store_and_erase_never_touch_the_tokens() {
    let mut s = two_account_store();
    let req = "protocol=https\nhost=github.com\npath=TuanKietTran/x.git\nusername=TuanKietTran\npassword=attacker\n\n";
    assert!(ask("store", req, &mut s).unwrap().is_empty());
    assert!(ask("erase", req, &mut s).unwrap().is_empty());
    let after = ask(
        "get",
        "protocol=https\nhost=github.com\npath=TuanKietTran/x.git\n\n",
        &mut s,
    )
    .unwrap();
    assert_eq!(field(&after, "password"), Some("tok-tuan"));
}

#[test]
fn guessing_among_several_accounts_is_reported_and_explicit_routing_is_not() {
    let s = two_account_store();
    let owner = s.route("github.com", Some("TuanKietTran/x.git")).unwrap();
    assert_eq!(owner.why, RouteWhy::Owner);
    assert!(owner.guess_warning().is_none());

    let guessed = s.route("github.com", Some("stranger/x.git")).unwrap();
    assert_eq!(guessed.why, RouteWhy::Default);
    let w = guessed.guess_warning().unwrap();
    assert!(w.contains("stranger") && w.contains("anchor owners"), "{w}");

    let blind = s.route("github.com", None).unwrap();
    assert!(blind.guess_warning().unwrap().contains("useHttpPath"));

    // a single account on the host is never a guess
    let solo = Store {
        path: "unused".into(),
        accounts: vec![acct("codeberg.org", "me", true)],
    };
    assert!(solo
        .route("codeberg.org", Some("whoever/x"))
        .unwrap()
        .guess_warning()
        .is_none());
}

#[test]
fn missing_token_and_unreachable_store_are_told_apart() {
    init();
    assert_eq!(
        store::probe_secret("github.com/never-signed-in"),
        SecretState::Missing
    );
    assert!(
        matches!(store::probe_secret("down.example/someone"), SecretState::Unreachable(why) if why.contains("D-Bus"))
    );
    store::set_secret("github.com/present", "tok").unwrap();
    assert_eq!(
        store::probe_secret("github.com/present"),
        SecretState::Present
    );

    let mut s = Store {
        path: "unused".into(),
        accounts: vec![
            acct("github.com", "never-signed-in", true),
            acct("down.example", "someone", true),
        ],
    };
    let missing = anchor_core::access_token(&mut s, "github.com/never-signed-in")
        .unwrap_err()
        .to_string();
    assert!(
        missing.contains("no token for github.com/never-signed-in")
            && missing.contains("anchor login"),
        "{missing}"
    );
    assert!(!missing.contains("cannot read"), "{missing}");

    let unreachable = anchor_core::access_token(&mut s, "down.example/someone")
        .unwrap_err()
        .to_string();
    assert!(
        unreachable.contains("cannot read the credential store")
            && unreachable.contains("may still be signed in"),
        "{unreachable}"
    );
    assert!(!unreachable.contains("no token for"), "{unreachable}");
}

#[test]
fn helper_reports_an_unreachable_store_instead_of_staying_silent() {
    init();
    let mut s = Store {
        path: "unused".into(),
        accounts: vec![acct("down.example", "someone", true)],
    };
    let err = ask(
        "get",
        "protocol=https\nhost=down.example\npath=someone/x.git\n\n",
        &mut s,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("cannot read the credential store"), "{err}");
}

/// `anchor sync` must leave anchor as git's only helper for the host (empty reset entry first, so an inherited
/// `gh auth git-credential` is cleared) and keep usehttppath on, which owner routing depends on.
#[test]
fn git_helper_replaces_gh_resets_inherited_helpers_and_keeps_usehttppath() {
    let dir = std::env::temp_dir().join(format!("anchor-helper-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("gitconfig");
    std::fs::write(
        &cfg,
        "[credential \"https://github.com\"]\n\thelper =\n\thelper = !/usr/bin/gh auth git-credential\n\tusehttppath = true\n[credential \"https://gitlab.com\"]\n\thelper = store\n",
    )
    .unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", &cfg);
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    std::env::set_var("ANCHOR_HOME", &dir);

    let exe = Path::new("/opt/anchor/bin/anchor");
    anchor_core::sync::git_helper("github.com", exe).unwrap();

    let raw = |key: &str| {
        let o = std::process::Command::new("git")
            .args(["config", "--global", "--get-all", key])
            .output()
            .unwrap();
        String::from_utf8(o.stdout).unwrap()
    };
    let helpers: Vec<String> = raw("credential.https://github.com.helper")
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(
        helpers,
        vec!["".to_string(), anchor_core::sync::helper_value(exe)],
        "reset entry first, anchor last, gh gone"
    );
    assert_eq!(
        raw("credential.https://github.com.usehttppath").trim(),
        "true"
    );
    // other hosts are left alone, and what was replaced is kept in a backup
    assert_eq!(raw("credential.https://gitlab.com.helper").trim(), "store");
    let backup = std::fs::read_to_string(dir.join("git-helper-backup.txt")).unwrap();
    assert!(backup.contains("gh auth git-credential"), "{backup}");

    // idempotent
    assert_eq!(
        anchor_core::sync::git_helper("github.com", exe).unwrap(),
        "already set"
    );
    std::fs::remove_dir_all(&dir).ok();
}
