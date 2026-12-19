-- hobereau Neovim setup (HM-107 A4): nvim-dap rides the real lldb-dap
-- adapter with the HM-90-generated configuration (source-map over the
-- hermetic @repo token), and sourcekit-lsp discovers `hobereau bsp`
-- through the buildServer.json the server writes on startup.
-- `luac -p` (the CI lane) parses this file.

local M = {}

-- The worktree root `hobereau --repo` names (git or cwd).
local function repo_root()
  local handle = vim.fn.system({ "git", "rev-parse", "--show-toplevel" })
  local root = vim.trim(handle or "")
  if root == "" or vim.v.shell_error ~= 0 then
    return vim.fn.getcwd()
  end
  return root
end

-- The build id the latest journal carries (the event stream the results
-- render from rides the journal; `hobereau test --json` names it).
local function latest_journal(cache_dir)
  local dir = cache_dir .. "/journals"
  local journals = vim.fn.glob(dir .. "/*.ndjson", false, true)
  table.sort(journals)
  return journals[#journals]
end

--- Configure nvim-dap with the hobereau lldb-dap adapter. The launch
--- configuration mirrors hbr-device's generated launch.json (HM-90 A3):
--- type lldb-dap, the program under build/, the source map @repo ->
--- checkout so breakpoints resolve in hermetic builds.
function M.setup_dap(opts)
  opts = opts or {}
  local dap = require("dap")
  local root = repo_root()
  local cache = opts.cache_dir or (root .. "/.hobereau/cache")
  dap.adapters.lldb_dap = {
    type = "executable",
    command = opts.lldb_dap_path or "lldb-dap",
    env = { DEVELOPER_DIR = opts.developer_dir or "" },
  }
  dap.configurations.swift = {
    {
      name = "hobereau: launch build/bin",
      type = "lldb_dap",
      request = "launch",
      program = opts.program or (root .. "/build/bin/HelloApp"),
      cwd = root,
      sourceMap = { ["@repo"] = root },
      initCommands = {
        "settings set target.source-map @repo " .. root,
      },
      stopOnEntry = false,
    },
  }
  -- The journal the run events ride (read-only: the extension-model
  -- fallback for the test results).
  M.latest_journal = function()
    return latest_journal(cache)
  end
end

--- Configure the Swift LSP: sourcekit-lsp picks up `hobereau bsp`'s
--- discovery files from the workspace root (buildServer.json).
function M.setup_lsp(opts)
  opts = opts or {}
  local lspconfig = require("lspconfig")
  local root = repo_root()
  if vim.fn.filereadable(root .. "/buildServer.json") == 0 then
    vim.notify(
      "hobereau: no buildServer.json — run `hobereau bsp` once so sourcekit-lsp discovers the build server",
      vim.log.levels.INFO
    )
  end
  lspconfig.sourcekit.setup({
    cmd = opts.sourcekit_path or { "sourcekit-lsp" },
    root_dir = root,
    capabilities = opts.capabilities,
  })
end

return M
