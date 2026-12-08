use crate::value::{self, Value};

pub type GResult<T = Value> = Result<T, Value>;

pub fn git_err(e: git2::Error) -> Value {
    let class = match e.class() {
        git2::ErrorClass::None => "none",
        git2::ErrorClass::NoMemory => "nomemory",
        git2::ErrorClass::Os => "os",
        git2::ErrorClass::Invalid => "invalid",
        git2::ErrorClass::Reference => "reference",
        git2::ErrorClass::Zlib => "zlib",
        git2::ErrorClass::Repository => "repository",
        git2::ErrorClass::Config => "config",
        git2::ErrorClass::Regex => "regex",
        git2::ErrorClass::Odb => "odb",
        git2::ErrorClass::Index => "index",
        git2::ErrorClass::Object => "object",
        git2::ErrorClass::Net => "net",
        git2::ErrorClass::Tag => "tag",
        git2::ErrorClass::Tree => "tree",
        git2::ErrorClass::Indexer => "indexer",
        git2::ErrorClass::Ssl => "ssl",
        git2::ErrorClass::Submodule => "submodule",
        git2::ErrorClass::Thread => "thread",
        git2::ErrorClass::Stash => "stash",
        git2::ErrorClass::Checkout => "checkout",
        git2::ErrorClass::FetchHead => "fetchhead",
        git2::ErrorClass::Merge => "merge",
        git2::ErrorClass::Ssh => "ssh",
        git2::ErrorClass::Filter => "filter",
        git2::ErrorClass::Revert => "revert",
        git2::ErrorClass::Callback => "callback",
        git2::ErrorClass::CherryPick => "cherrypick",
        git2::ErrorClass::Describe => "describe",
        git2::ErrorClass::Rebase => "rebase",
        git2::ErrorClass::Filesystem => "filesystem",
        git2::ErrorClass::Patch => "patch",
        git2::ErrorClass::Worktree => "worktree",
        git2::ErrorClass::Sha1 => "sha",
        git2::ErrorClass::Http => "http",
    };
    let code = match e.code() {
        git2::ErrorCode::GenericError => "generic",
        git2::ErrorCode::NotFound => "not_found",
        git2::ErrorCode::Exists => "exists",
        git2::ErrorCode::Ambiguous => "ambiguous",
        git2::ErrorCode::BufSize => "bufsize",
        git2::ErrorCode::User => "user",
        git2::ErrorCode::BareRepo => "bare_repo",
        git2::ErrorCode::UnbornBranch => "unborn_branch",
        git2::ErrorCode::Unmerged => "unmerged",
        git2::ErrorCode::NotFastForward => "not_fast_forward",
        git2::ErrorCode::InvalidSpec => "invalid_spec",
        git2::ErrorCode::Conflict => "conflict",
        git2::ErrorCode::Locked => "locked",
        git2::ErrorCode::Modified => "modified",
        git2::ErrorCode::Auth => "auth",
        git2::ErrorCode::Certificate => "certificate",
        git2::ErrorCode::Applied => "applied",
        git2::ErrorCode::Peel => "peel",
        git2::ErrorCode::Eof => "eof",
        git2::ErrorCode::Invalid => "invalid",
        git2::ErrorCode::Uncommitted => "uncommitted",
        git2::ErrorCode::Directory => "directory",
        git2::ErrorCode::MergeConflict => "merge_conflict",
        git2::ErrorCode::HashsumMismatch => "hashsum_mismatch",
        git2::ErrorCode::IndexDirty => "index_dirty",
        git2::ErrorCode::ApplyFail => "apply_fail",
        git2::ErrorCode::Owner => "owner",
        git2::ErrorCode::Timeout => "timeout",
    };
    value::err_map(code, Some(class), e.message().to_string())
}

pub fn lua_err(message: impl Into<String>) -> Value {
    value::err_map("invalid_argument", Some("invalid"), message)
}

pub fn internal_err(message: impl Into<String>) -> Value {
    value::err_map("internal", Some("internal"), message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value;

    #[test]
    fn git_err_maps_code_class_and_message() {
        let err = git2::Error::from_str("boom");
        let mapped = git_err(err);
        let Value::Map(map) = mapped else { panic!("expected map"); };

        assert!(matches!(map.get("code"), Some(Value::String(s)) if s == "generic"));
        assert!(matches!(map.get("class"), Some(Value::String(s)) if !s.is_empty()));
        assert!(matches!(map.get("message"), Some(Value::String(s)) if s == "boom"));
    }

    #[test]
    fn lua_err_shape() {
        let Value::Map(map) = lua_err("bad arg") else { panic!("expected map"); };
        assert!(matches!(map.get("code"), Some(Value::String(s)) if s == "invalid_argument"));
        assert!(matches!(map.get("class"), Some(Value::String(s)) if s == "invalid"));
        assert!(matches!(map.get("message"), Some(Value::String(s)) if s == "bad arg"));
    }
}
