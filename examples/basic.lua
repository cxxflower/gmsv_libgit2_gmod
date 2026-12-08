-- garrysmod/lua/autorun/server/git_example.lua
require("libgit2")

print("[libgit2]", util.TableToJSON(libgit2.version()))
print("[libgit2 features]", util.TableToJSON(libgit2.features()))

-- clone (async, with callback)
libgit2.clone("https://github.com/Facepunch/garrysmod.git", "garrysmod/data/gm_test", {
    branch = "master",
}, function(repo, err)
    if err then
        print("[libgit2] clone error:", err.message)
        return
    end

    print("[libgit2] cloned to", repo:path())

    repo:log({ limit = 5 }, function(commits, err2)
        if err2 then print("log error", err2.message) return end
        for _, c in ipairs(commits) do
            print(string.sub(c.oid, 1, 8), c.summary)
        end
    end)
end)
