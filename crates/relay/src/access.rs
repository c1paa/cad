//! Who may do what: roles, links that carry a role, accounts.
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tenon_doc::doc::{now_ms, secret};

/// Every role may do what the ones before it may.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// the shape in a web browser, without history and sizes
    Look,
    /// the whole document, read only
    View,
    Comment,
    Edit,
    /// also hands out rights
    Owner,
}
impl Role {
    pub fn parse(s: &str) -> Result<Role, String> {
        serde_json::from_value(json!(s))
            .map_err(|_| format!("unknown role '{s}' (look, view, comment, edit, owner)"))
    }
    pub fn name(self) -> &'static str {
        match self {
            Role::Look => "look",
            Role::View => "view",
            Role::Comment => "comment",
            Role::Edit => "edit",
            Role::Owner => "owner",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    pub key: String,
    pub role: Role,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub made: u64,
    /// end of validity, milliseconds since 1970
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

/// Rights of one document.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Access {
    /// sharing goes on when the program starts again
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub members: BTreeMap<String, Role>,
}

/// Compares without telling by the time it takes how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (p, q)| x | (p ^ q)) == 0
}

/// How somebody got in; decides again when rights change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pass {
    pub key: String,
    pub user: Option<String>,
}

impl Access {
    pub fn load(p: &Path) -> Access {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, p: &Path) -> Result<(), String> {
        write_private(
            p,
            &serde_json::to_string_pretty(self).map_err(|e| e.to_string())?,
        )
    }
    pub fn role(&self, p: &Pass) -> Option<Role> {
        let now = now_ms();
        let l = self
            .links
            .iter()
            .filter(|l| {
                !p.key.is_empty() && same(&l.key, &p.key) && l.until.is_none_or(|u| u > now)
            })
            .map(|l| l.role)
            .max();
        l.max(p.user.as_ref().and_then(|u| self.members.get(u).copied()))
    }
    pub fn add(&mut self, role: Role, name: &str, days: Option<f64>) -> Link {
        let l = Link {
            id: secret(6),
            key: secret(22),
            role,
            name: name.chars().take(80).collect(),
            made: now_ms(),
            until: days
                .filter(|d| *d > 0.0)
                .map(|d| now_ms() + (d * 86_400_000.0) as u64),
        };
        self.links.push(l.clone());
        l
    }
    /// The link of a role that has no name and no end, made when it is asked for the first time.
    pub fn plain(&mut self, role: Role) -> Link {
        self.links
            .iter()
            .find(|l| l.role == role && l.name.is_empty() && l.until.is_none())
            .cloned()
            .unwrap_or_else(|| self.add(role, "", None))
    }
}

pub fn write_private(p: &Path, t: &str) -> Result<(), String> {
    let tmp = p.with_extension("new");
    let er = |e: std::io::Error| format!("{}: {e}", p.display());
    std::fs::write(&tmp, t).map_err(er)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, p).map_err(er)
}

// --- accounts -------------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct User {
    pub name: String,
    hash: String,
    #[serde(default)]
    pub admin: bool,
    pub made: u64,
}
#[derive(Default, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    users: BTreeMap<String, User>,
    /// hash of a session token -> user, last use
    #[serde(default)]
    sessions: BTreeMap<String, (String, u64)>,
    /// hash of an invitation -> end of validity, admin
    #[serde(default)]
    invites: BTreeMap<String, (u64, bool)>,
}

/// Accounts of a server, kept in one file.
pub struct Accounts {
    file: PathBuf,
    b: Mutex<Book>,
    seen: Mutex<Option<std::time::SystemTime>>,
    fails: Mutex<HashMap<String, (u32, Instant)>>,
}

fn digest(t: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(t.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
/// Names are compared without regard to case.
fn uid(name: &str) -> String {
    name.trim().to_lowercase()
}
const SESSION_DAYS: u64 = 90;

impl Accounts {
    pub fn open(dir: &Path) -> Accounts {
        let file = dir.join("accounts.json");
        let a = Accounts {
            file,
            b: Default::default(),
            seen: Default::default(),
            fails: Default::default(),
        };
        a.refresh();
        a
    }
    /// The command line may have changed the file behind our back.
    fn refresh(&self) {
        let t = std::fs::metadata(&self.file)
            .and_then(|m| m.modified())
            .ok();
        let mut b = self.b.lock();
        let mut seen = self.seen.lock();
        if t.is_some() && *seen != t {
            if let Some(n) = std::fs::read_to_string(&self.file)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
            {
                *b = n;
                *seen = t;
            }
        }
    }
    fn save(&self, b: &Book) -> Result<(), String> {
        write_private(
            &self.file,
            &serde_json::to_string_pretty(b).map_err(|e| e.to_string())?,
        )?;
        *self.seen.lock() = std::fs::metadata(&self.file)
            .and_then(|m| m.modified())
            .ok();
        Ok(())
    }
    pub fn is_empty(&self) -> bool {
        self.b.lock().users.is_empty()
    }
    /// A code that lets one person make an account within a week.
    pub fn invite(&self, admin: bool) -> Result<String, String> {
        let c = secret(20);
        let mut b = self.b.lock();
        b.invites.retain(|_, (t, _)| *t > now_ms());
        b.invites
            .insert(digest(&c), (now_ms() + 7 * 86_400_000, admin));
        self.save(&b)?;
        Ok(c)
    }
    pub fn signup(&self, invite: &str, name: &str, password: &str) -> Result<String, String> {
        use argon2::password_hash::{rand_core::OsRng, PasswordHasher, SaltString};
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 40
            || name
                .chars()
                .any(|c| c.is_control() || "<>\"'/\\".contains(c))
        {
            return Err("choose a name of 1 to 40 letters or digits".into());
        }
        if password.chars().count() < 8 {
            return Err("the password needs at least 8 characters".into());
        }
        self.refresh();
        let h = argon2::Argon2::default()
            .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
            .map_err(|e| e.to_string())?
            .to_string();
        let mut b = self.b.lock();
        let d = digest(invite);
        let admin = match b.invites.get(&d) {
            Some((t, a)) if *t > now_ms() => *a,
            _ => return Err("this invitation is not valid any more: ask for a new one".into()),
        };
        if b.users.contains_key(&uid(name)) {
            return Err("this name is taken".into());
        }
        b.invites.remove(&d);
        b.users.insert(
            uid(name),
            User {
                name: name.into(),
                hash: h,
                admin,
                made: now_ms(),
            },
        );
        let t = self.session(&mut b, &uid(name));
        self.save(&b)?;
        Ok(t)
    }
    fn session(&self, b: &mut Book, u: &str) -> String {
        let t = secret(40);
        let old = now_ms().saturating_sub(SESSION_DAYS * 86_400_000);
        b.sessions.retain(|_, (_, seen)| *seen > old);
        b.sessions.insert(digest(&t), (u.into(), now_ms()));
        t
    }
    pub fn login(&self, name: &str, password: &str) -> Result<String, String> {
        use argon2::password_hash::{PasswordHash, PasswordVerifier};
        let u = uid(name);
        {
            let mut f = self.fails.lock();
            f.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(600));
            if f.get(&u)
                .is_some_and(|(n, t)| *n >= 5 && t.elapsed() < Duration::from_secs(60))
            {
                return Err("too many attempts: wait a minute".into());
            }
        }
        self.refresh();
        let h = self.b.lock().users.get(&u).map(|x| x.hash.clone());
        // an unknown name costs as much time as a wrong password
        let dummy = "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$5xUoMmZk2GXmDWCLlV7sCkHAdPTUhhnuaTNMkgbJtlQ";
        let ok = PasswordHash::new(h.as_deref().unwrap_or(dummy)).is_ok_and(|p| {
            argon2::Argon2::default()
                .verify_password(password.as_bytes(), &p)
                .is_ok()
        });
        if !ok || h.is_none() {
            let mut f = self.fails.lock();
            let e = f.entry(u).or_insert((0, Instant::now()));
            *e = (e.0 + 1, Instant::now());
            return Err("wrong name or password".into());
        }
        self.fails.lock().remove(&u);
        let mut b = self.b.lock();
        let t = self.session(&mut b, &u);
        self.save(&b)?;
        Ok(t)
    }
    pub fn logout(&self, token: &str) {
        let mut b = self.b.lock();
        if b.sessions.remove(&digest(token)).is_some() {
            let _ = self.save(&b);
        }
    }
    /// The user behind a session token.
    pub fn who(&self, token: &str) -> Option<(String, User)> {
        if token.is_empty() {
            return None;
        }
        self.refresh();
        let mut b = self.b.lock();
        let now = now_ms();
        let d = digest(token);
        let (u, seen) = b.sessions.get(&d).cloned()?;
        if now.saturating_sub(seen) > SESSION_DAYS * 86_400_000 {
            return None;
        }
        if now.saturating_sub(seen) > 86_400_000 {
            b.sessions.insert(d, (u.clone(), now));
            let _ = self.save(&b);
        }
        let x = b.users.get(&u)?.clone();
        Some((u, x))
    }
    pub fn find(&self, name: &str) -> Option<(String, String)> {
        let b = self.b.lock();
        b.users.get(&uid(name)).map(|u| (uid(name), u.name.clone()))
    }
    pub fn name_of(&self, id: &str) -> String {
        self.b
            .lock()
            .users
            .get(id)
            .map_or(id.to_string(), |u| u.name.clone())
    }
    pub fn list(&self) -> Value {
        self.b
            .lock()
            .users
            .values()
            .map(|u| json!({"name": u.name, "admin": u.admin, "made": u.made}))
            .collect()
    }
    pub fn remove(&self, name: &str) -> Result<(), String> {
        let mut b = self.b.lock();
        let u = uid(name);
        b.users
            .remove(&u)
            .ok_or_else(|| format!("no account '{name}'"))?;
        b.sessions.retain(|_, (x, _)| *x != u);
        self.save(&b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_members_give_roles() {
        let mut a = Access::default();
        let v = a.add(Role::View, "", None);
        let e = a.add(Role::Edit, "for Anna", Some(1.0));
        let gone = a.add(Role::Owner, "old", Some(1.0));
        a.links.iter_mut().find(|l| l.id == gone.id).unwrap().until = Some(now_ms() - 1);
        let k = |k: &str| Pass {
            key: k.into(),
            user: None,
        };
        assert_eq!(a.role(&k(&v.key)), Some(Role::View));
        assert_eq!(a.role(&k(&e.key)), Some(Role::Edit));
        assert_eq!(a.role(&k(&gone.key)), None);
        assert_eq!(a.role(&k("")), None);
        assert_eq!(a.role(&k("nonsense")), None);
        a.members.insert("boris".into(), Role::Comment);
        assert_eq!(
            a.role(&Pass {
                key: v.key.clone(),
                user: Some("boris".into())
            }),
            Some(Role::Comment)
        );
        assert_eq!(a.plain(Role::View).key, v.key);
        assert_ne!(a.plain(Role::Edit).key, e.key);
    }

    #[test]
    fn accounts_need_an_invitation_and_the_right_password() {
        let d = std::env::temp_dir().join(format!("tenon-acc-{}", secret(6)));
        std::fs::create_dir_all(&d).unwrap();
        let a = Accounts::open(&d);
        assert!(a.signup("guess", "Anna", "long enough").is_err());
        let i = a.invite(true).unwrap();
        assert!(a.signup(&i, "Anna", "short").is_err());
        let t = a.signup(&i, "Anna", "long enough").unwrap();
        assert!(
            a.signup(&i, "Boris", "long enough").is_err(),
            "an invitation works once"
        );
        assert!(a.who(&t).unwrap().1.admin);
        let a = Accounts::open(&d);
        assert_eq!(a.who(&t).unwrap().0, "anna");
        assert!(a.login("anna", "wrong").is_err());
        assert!(a.login("nobody", "long enough").is_err());
        let t2 = a.login("ANNA", "long enough").unwrap();
        a.logout(&t2);
        assert!(a.who(&t2).is_none() && a.who(&t).is_some());
        for _ in 0..5 {
            let _ = a.login("anna", "wrong");
        }
        assert!(a.login("anna", "long enough").unwrap_err().contains("wait"));
        let text = std::fs::read_to_string(d.join("accounts.json")).unwrap();
        assert!(!text.contains(&t) && !text.contains("long enough"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
