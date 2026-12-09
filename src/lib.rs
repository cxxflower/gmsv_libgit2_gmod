#![allow(unsafe_op_in_unsafe_fn, dead_code)]

mod error;
mod repo;
mod runtime;
mod task;
mod util;
mod value;

use error::git_err;
use value::Value;

#[gmod::gmod13_open]
unsafe fn gmod13_open(lua: gmod::lua::State) -> i32 {
    // ensure git2 is initialized (git2 crate does this, but explicit is fine)
    let _ = git2::Version::get();

    lua.new_table();

    register_function(lua, "version", l_version);
    register_function(lua, "features", l_features);
    register_function(lua, "open", l_open);
    register_function(lua, "init", l_init);
    register_function(lua, "clone", l_clone);
    register_function(lua, "discover", l_discover);
    register_function(lua, "is_repo", l_is_repo);
    register_function(lua, "_drain", l_drain);
    register_async_helpers(lua);

    lua.set_global(gmod::lua_string!("libgit2"));

    // hook.Add("Think", "gmsv_libgit2_drain", libgit2._drain)
    register_think_hook(lua);

    0
}

#[gmod::gmod13_close]
unsafe fn gmod13_close(_lua: gmod::lua::State) -> i32 {
    runtime::shutdown();
    0
}

unsafe fn register_function(lua: gmod::lua::State, name: &str, f: unsafe extern "C-unwind" fn(gmod::lua::State) -> i32) {
    lua.push_function(f);
    // set_field wants LuaString; for dynamic names use push+set_table
    let cname = std::ffi::CString::new(name).unwrap();
    lua.set_field(-2, cname.as_ptr());
}

unsafe fn register_async_helpers(lua: gmod::lua::State) {
    lua.load_buffer(include_str!("async.lua").as_bytes(), gmod::lua_string!("gmsv_libgit2.async"))
        .expect("load built-in async helpers");
    lua.push_value(-2); // `M` is under the loaded chunk; pass it as the chunk argument.

    if lua.pcall(1, 0, 0) != 0 {
        let message = lua.get_string(-1).map(|s| s.into_owned()).unwrap_or_else(|| "unknown Lua error".to_string());
        lua.pop();
        eprintln!("[gmsv_libgit2] failed to register async helpers: {message}");
    }
}

unsafe fn register_think_hook(lua: gmod::lua::State) {
    // hook.Add("Think", "gmsv_libgit2_drain", function() libgit2._drain() end)
    lua.get_global(gmod::lua_string!("hook"));
    if !lua.is_table(-1) {
        lua.pop();
        return;
    }
    lua.get_field(-1, gmod::lua_string!("Add"));
    if !lua.is_function(-1) {
        lua.pop_n(2);
        return;
    }
    lua.push_string("Think");
    lua.push_string("gmsv_libgit2_drain");
    // push libgit2._drain
    lua.get_global(gmod::lua_string!("libgit2"));
    if lua.is_table(-1) {
        lua.get_field(-1, gmod::lua_string!("_drain"));
        lua.remove(-2); // remove libgit2 table
    } else {
        lua.pop();
        lua.push_nil();
    }
    if lua.pcall_ignore(3, 0) {
        // ok
    }
    lua.pop(); // hook table
}

unsafe fn push_error(lua: gmod::lua::State, e: Value) -> i32 {
    lua.push_nil();
    e.push(lua);
    2
}

unsafe fn push_ok(lua: gmod::lua::State, v: Value) -> i32 {
    v.push(lua);
    1
}

unsafe fn push_async(lua: gmod::lua::State, job: impl FnOnce(runtime::TaskContext) -> Result<Value, Value> + Send + 'static) -> i32 {
    let callback = util::opt_callback(lua, 3).or_else(|| util::opt_callback(lua, 2)).or_else(|| util::opt_callback(lua, 4));
    let id = runtime::submit(callback, job);
    task::push_task_userdata(lua, id);
    1
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_version(lua: gmod::lua::State) -> i32 {
    let v = git2::Version::get();
    let (major, minor, rev) = v.libgit2_version();
    let mut m = std::collections::BTreeMap::new();
    m.insert("major".into(), Value::Integer(major as i64));
    m.insert("minor".into(), Value::Integer(minor as i64));
    m.insert("rev".into(), Value::Integer(rev as i64));
    m.insert("string".into(), Value::String(format!("{}.{}.{}", major, minor, rev)));
    m.insert("crate".into(), Value::String(v.crate_version().to_string()));
    Value::Map(m).push(lua);
    1
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_features(lua: gmod::lua::State) -> i32 {
    let f = git2::Version::get();
    let mut m = std::collections::BTreeMap::new();
    m.insert("https".into(), Value::Bool(f.https()));
    m.insert("ssh".into(), Value::Bool(f.ssh()));
    m.insert("nsec".into(), Value::Bool(f.nsec()));
    Value::Map(m).push(lua);
    1
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_open(lua: gmod::lua::State) -> i32 {
    let path = match util::check_string(lua, 1) {
        Ok(v) => v,
        Err(e) => return push_error(lua, e),
    };
    push_async(lua, move |_ctx| {
        let repo = git2::Repository::open(&path).map_err(git_err)?;
        let id = repo::insert(repo);
        Ok(Value::Repo(id))
    })
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_init(lua: gmod::lua::State) -> i32 {
    let path = match util::check_string(lua, 1) {
        Ok(v) => v,
        Err(e) => return push_error(lua, e),
    };
    let bare = util::opt_bool(lua, 2).unwrap_or(false);
    push_async(lua, move |_ctx| {
        let repo = if bare {
            git2::Repository::init_bare(&path).map_err(git_err)?
        } else {
            git2::Repository::init(&path).map_err(git_err)?
        };
        let id = repo::insert(repo);
        Ok(Value::Repo(id))
    })
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_clone(lua: gmod::lua::State) -> i32 {
    let url = match util::check_string(lua, 1) {
        Ok(v) => v,
        Err(e) => return push_error(lua, e),
    };
    let path = match util::check_string(lua, 2) {
        Ok(v) => v,
        Err(e) => return push_error(lua, e),
    };
    let opts = util::opt_table_options(lua, 3);
    push_async(lua, move |ctx| {
        let mut builder = git2::build::RepoBuilder::new();
        let mut fetch_opts = git2::FetchOptions::new();
        let mut callbacks = git2::RemoteCallbacks::new();
        util::apply_remote_callbacks(&mut callbacks, &opts, Some(&ctx));
        fetch_opts.remote_callbacks(callbacks);
        if let Some(branch) = opts.get("branch").and_then(|v| v.as_str()) {
            builder.branch(branch);
        }
        if let Some(bare) = opts.get("bare").and_then(|v| v.as_bool()) {
            builder.bare(bare);
        }
        builder.fetch_options(fetch_opts);
        let repo = builder.clone(&url, std::path::Path::new(&path)).map_err(git_err)?;
        let id = repo::insert(repo);
        Ok(Value::Repo(id))
    })
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_discover(lua: gmod::lua::State) -> i32 {
    let path = match util::check_string(lua, 1) {
        Ok(v) => v,
        Err(e) => return push_error(lua, e),
    };
    push_async(lua, move |_ctx| {
        let p = git2::Repository::discover_path(&path, &[] as &[&std::ffi::OsStr]).map_err(git_err)?;
        Ok(Value::String(p.to_string_lossy().into_owned()))
    })
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_is_repo(lua: gmod::lua::State) -> i32 {
    let path = match util::check_string(lua, 1) {
        Ok(v) => v,
        Err(e) => return push_error(lua, e),
    };
    match git2::Repository::open(&path) {
        Ok(_) => { lua.push_boolean(true); 1 }
        Err(_) => { lua.push_boolean(false); 1 }
    }
}

#[gmod::lua_function]
unsafe extern "C-unwind" fn l_drain(lua: gmod::lua::State) -> i32 {
    let items = runtime::drain_completions();
    for (id, res, cb) in items {
        if let Some(cb_ref) = cb {
            lua.from_reference(cb_ref);
            if lua.is_function(-1) {
                match res {
                    Ok(v) => { v.push(lua); lua.push_nil(); }
                    Err(e) => { lua.push_nil(); e.push(lua); }
                }
                let _ = lua.pcall_ignore(2, 0);
            } else {
                lua.pop();
            }
            lua.dereference(cb_ref);
        }
        // State cleanup is handled by runtime/task (__gc, drain for callback tasks, poll take for polled tasks).
        let _ = id;
    }
    0
}
