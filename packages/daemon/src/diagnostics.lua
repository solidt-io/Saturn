-- Ask the built-in LSP client about an in-memory buffer. Never load user init,
-- workspace configuration, modelines or an on-save build.
local opts = vim.json.decode(io.read("*a"))
local buf = vim.api.nvim_get_current_buf()
vim.bo[buf].modeline = false
vim.api.nvim_buf_set_name(buf, opts.file)
vim.bo[buf].filetype = opts.language
vim.api.nvim_buf_set_lines(buf,0,-1,false,vim.split(opts.text:gsub("\r\n","\n"),"\n",{plain=true}))
local issues, received
local id = vim.lsp.start({
  name = "saturn-check", cmd = opts.cmd, root_dir = vim.fn.getcwd(),
  handlers = {
    ["textDocument/publishDiagnostics"] = function(_, result)
      if not result or vim.uri_to_fname(result.uri) ~= opts.file then return end
      issues = {}
      for _, item in ipairs(result.diagnostics or {}) do
        table.insert(issues, {line=item.range.start.line+1,message=item.message:sub(1,2000)})
        if #issues >= 200 then break end
      end
      received = vim.uv.now()
    end
  }
}, {bufnr=buf})
if id then
  vim.wait(11000,function() return received and vim.uv.now()-received>700 end,50)
  vim.lsp.stop_client(id,true)
end
io.write(vim.json.encode(issues and {issues=issues} or {error="No diagnostics received within 11 seconds"}))
