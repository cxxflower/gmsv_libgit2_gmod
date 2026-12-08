use std::collections::BTreeMap;
use std::ffi::CString;

use crate::error::lua_err;
use crate::value::Value;

pub unsafe fn check_string(lua: gmod::lua::State, index: i32) -> Result<String, Value> {
    if lua.is_none_or_nil(index) {
        return Err(lua_err(format!("argument #{index} must be a string")));
    }
    // get_string converts to string on stack; better check type first
    match lua.get_string(index) {
        Some(s) => Ok(s.into_owned()),
        None => Err(lua_err(format!("argument #{index} must be a string"))),
    }
}

pub unsafe fn opt_string(lua: gmod::lua::State, index: i32) -> Option<String> {
    if lua.is_none_or_nil(index) { return None; }
    lua.get_string(index).map(|s| s.into_owned())
}

pub unsafe fn opt_bool(lua: gmod::lua::State, index: i32) -> Option<bool> {
    if lua.is_none_or_nil(index) { return None; }
    if lua.is_boolean(index) || lua.lua_type(index) == 1 /* LUA_TBOOLEAN */ {
        return Some(lua.get_boolean(index));
    }
    None
}

pub unsafe fn opt_integer(lua: gmod::lua::State, index: i32) -> Option<i64> {
    if lua.is_none_or_nil(index) { return None; }
    Some(lua.to_number(index) as i64)
}

pub unsafe fn opt_callback(lua: gmod::lua::State, index: i32) -> Option<i32> {
    if lua.is_function(index) {
        lua.push_value(index);
        return Some(lua.reference());
    }
    None
}

#[derive(Clone, Debug, Default)]
pub struct Opts {
    map: BTreeMap<String, OptValue>,
}

#[derive(Clone, Debug)]
pub enum OptValue {
    Bool(bool),
    Number(f64),
    String(String),
    Table(BTreeMap<String, OptValue>),
}

impl Opts {
    pub fn get(&self, key: &str) -> Option<&OptValue> {
        self.map.get(key)
    }
    pub fn get_table(&self, key: &str) -> Option<&BTreeMap<String, OptValue>> {
        match self.map.get(key) {
            Some(OptValue::Table(t)) => Some(t),
            _ => None,
        }
    }
}

impl OptValue {
    pub fn as_str(&self) -> Option<&str> {
        match self { OptValue::String(s) => Some(s), _ => None }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self { OptValue::Bool(b) => Some(*b), _ => None }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self { OptValue::Number(n) => Some(*n), _ => None }
    }
    pub fn as_table(&self) -> Option<&BTreeMap<String, OptValue>> {
        match self { OptValue::Table(t) => Some(t), _ => None }
    }
}

pub unsafe fn opt_table_options(lua: gmod::lua::State, index: i32) -> Opts {
    let mut opts = Opts { map: BTreeMap::new() };
    if !lua.is_table(index) { return opts; }
    read_table_into(lua, index, &mut opts.map, 0);
    opts
}

unsafe fn read_table_into(lua: gmod::lua::State, index: i32, out: &mut BTreeMap<String, OptValue>, depth: i32) {
    if depth > 4 { return; }
    let abs = abs_index(lua, index);
    lua.push_nil();
    while lua.next(abs) != 0 {
        // key at -2, value at -1
        let key = if lua.lua_type(-2) == 4 /* string */ {
            lua.get_string(-2).map(|s| s.into_owned())
        } else if lua.lua_type(-2) == 3 /* number */ {
            Some(lua.to_number(-2).to_string())
        } else {
            None
        };
        if let Some(key) = key {
            let val = read_value(lua, -1, depth);
            if let Some(val) = val {
                out.insert(key, val);
            }
        }
        lua.pop();
    }
}

unsafe fn abs_index(lua: gmod::lua::State, index: i32) -> i32 {
    if index > 0 || index <= gmod::lua::LUA_REGISTRYINDEX { index } else { lua.get_top() + index + 1 }
}

unsafe fn read_value(lua: gmod::lua::State, index: i32, depth: i32) -> Option<OptValue> {
    let t = lua.lua_type(index);
    match t {
        0 => None, // nil
        1 => Some(OptValue::Bool(lua.get_boolean(index))),
        3 => Some(OptValue::Number(lua.to_number(index))),
        4 => lua.get_string(index).map(|s| OptValue::String(s.into_owned())),
        5 => {
            let mut m = BTreeMap::new();
            read_table_into(lua, index, &mut m, depth + 1);
            Some(OptValue::Table(m))
        }
        _ => None,
    }
}

pub fn apply_remote_callbacks(
    callbacks: &mut git2::RemoteCallbacks<'_>,
    opts: &Opts,
    ctx: Option<&crate::runtime::TaskContext>,
) {
    let cred = opts.get_table("cred").cloned();
    let ctx_cancel = ctx.cloned();
    callbacks.credentials(move |_url, username_from_url, allowed| {
        if let Some(ctx) = &ctx_cancel {
            if ctx.is_cancelled() {
                return Err(git2::Error::from_str("cancelled"));
            }
        }
        build_credentials(username_from_url, allowed, cred.as_ref())
    });

    if let Some(ctx) = ctx.cloned() {
        callbacks.transfer_progress(move |p| {
            if ctx.is_cancelled() {
                return false;
            }
            // keep lightweight; detailed progress can be polled later
            let _ = p;
            true
        });
    }
}

fn build_credentials(
    username_from_url: Option<&str>,
    allowed: git2::CredentialType,
    cred: Option<&BTreeMap<String, OptValue>>,
) -> Result<git2::Cred, git2::Error> {
    let cred = match cred {
        Some(c) => c,
        None => {
            if allowed.contains(git2::CredentialType::DEFAULT) {
                return git2::Cred::default();
            }
            if allowed.contains(git2::CredentialType::USERNAME) {
                return git2::Cred::username(username_from_url.unwrap_or("git"));
            }
            return Err(git2::Error::from_str("no credentials provided"));
        }
    };

    let username = cred.get("username").and_then(|v| v.as_str()).or(username_from_url);
    let token = cred.get("token").and_then(|v| v.as_str());
    let password = cred.get("password").and_then(|v| v.as_str());
    let private_key_path = cred.get("private_key_path").and_then(|v| v.as_str());
    let private_key = cred.get("private_key").and_then(|v| v.as_str());
    let public_key_path = cred.get("public_key_path").and_then(|v| v.as_str());
    let passphrase = cred.get("passphrase").and_then(|v| v.as_str());
    let use_agent = cred.get("use_agent").and_then(|v| v.as_bool()).unwrap_or(false);

    if allowed.contains(git2::CredentialType::SSH_KEY) {
        if let Some(key) = private_key {
            return git2::Cred::ssh_key_from_memory(
                username.unwrap_or("git"),
                public_key_path,
                key,
                passphrase,
            );
        }
        if let Some(path) = private_key_path {
            return git2::Cred::ssh_key(
                username.unwrap_or("git"),
                public_key_path.map(std::path::Path::new),
                std::path::Path::new(path),
                passphrase,
            );
        }
        if use_agent {
            return git2::Cred::ssh_key_from_agent(username.unwrap_or("git"));
        }
    }

    if allowed.contains(git2::CredentialType::USER_PASS_PLAINTEXT) {
        if let Some(token) = token {
            return git2::Cred::userpass_plaintext(username.unwrap_or("git"), token);
        }
        if let Some(password) = password {
            return git2::Cred::userpass_plaintext(username.unwrap_or(""), password);
        }
    }

    if allowed.contains(git2::CredentialType::USERNAME) {
        if let Some(username) = username {
            return git2::Cred::username(username);
        }
    }

    if allowed.contains(git2::CredentialType::DEFAULT) {
        return git2::Cred::default();
    }

    Err(git2::Error::from_str("no matching credentials for allowed type"))
}
