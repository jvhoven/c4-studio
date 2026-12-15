-- C4 Studio's Lua prelude. Runs before the user's init.lua.
--
-- Rust provides `c4` (keymap, command, on, ...) and, only while a command or
-- hook runs, `__c4_host`: low-level functions over a working copy of the
-- model. This file turns those into the `ctx` object scripts receive, with
-- elements and relationships as live objects:
--
--   local el = ctx.selection()
--   el.technology = "Rust"        -- writes through to the model
--   print(el.name, el.parent)     -- always reads the current state

-- Errors raised in Rust don't say where in init.lua they happened. This wraps
-- a Rust function so its errors name the user's line ("init.lua:12: ...").
local locate = __c4_locate
__c4_locate = nil

local function located(f)
  return function(...)
    local r = table.pack(pcall(f, ...))
    if not r[1] then
      error(locate(r[2]), 0)
    end
    return table.unpack(r, 2, r.n)
  end
end

local function wrap_all(t)
  local out = {}
  for k, v in pairs(t) do
    out[k] = type(v) == "function" and located(v) or v
  end
  return out
end

c4.keymap = wrap_all(c4.keymap)
for _, name in ipairs({ "command", "on" }) do
  c4[name] = located(c4[name])
end

local wrapped_host, wrapped_from
local function host()
  local h = rawget(_G, "__c4_host")
  if h == nil then
    error(locate("the model is only available inside a command or hook (use its ctx argument)"), 0)
  end
  if wrapped_from ~= h then
    wrapped_host, wrapped_from = wrap_all(h), h
  end
  return wrapped_host
end

local function id_of(x)
  if type(x) == "table" then
    return rawget(x, "id")
  end
  return x
end

local element, relationship

local element_methods = {}

function element_methods:children()
  local out = {}
  for _, t in ipairs(host().elements({ parent = rawget(self, "id") })) do
    out[#out + 1] = element(t.id)
  end
  return out
end

function element_methods:relationships()
  local out = {}
  for _, t in ipairs(host().relationships(rawget(self, "id"))) do
    out[#out + 1] = relationship(t.id)
  end
  return out
end

function element_methods:connect(other, opts)
  return relationship(host().connect(rawget(self, "id"), id_of(other), opts or {}))
end

function element_methods:update(fields)
  for k, v in pairs(fields) do
    host().set(rawget(self, "id"), k, v)
  end
  return self
end

function element_methods:remove()
  host().remove(rawget(self, "id"))
end

function element_methods:select()
  host().select(rawget(self, "id"))
end

function element_methods:open()
  host().open(rawget(self, "id"))
end

local ElementMT = {
  __index = function(self, k)
    local m = element_methods[k]
    if m then
      return m
    end
    local id = rawget(self, "id")
    local t = host().get(id)
    if t == nil then
      error("element " .. id .. " no longer exists", 2)
    end
    if k == "parent" and t.parent then
      return element(t.parent)
    end
    return t[k]
  end,
  __newindex = function(self, k, v)
    host().set(rawget(self, "id"), k, v)
  end,
  __eq = function(a, b)
    return rawget(a, "id") == rawget(b, "id")
  end,
  __tostring = function(self)
    local t = host().get(rawget(self, "id"))
    return t and (t.kind .. " " .. t.path) or ("deleted element " .. rawget(self, "id"))
  end,
}

element = function(id)
  return setmetatable({ id = id }, ElementMT)
end

local relationship_methods = {}

function relationship_methods:remove()
  host().remove(rawget(self, "id"))
end

function relationship_methods:select()
  host().select(rawget(self, "id"))
end

function relationship_methods:update(fields)
  for k, v in pairs(fields) do
    host().set_rel(rawget(self, "id"), k, v)
  end
  return self
end

local RelationshipMT = {
  __index = function(self, k)
    local m = relationship_methods[k]
    if m then
      return m
    end
    local id = rawget(self, "id")
    local t = host().get_rel(id)
    if t == nil then
      error("relationship " .. id .. " no longer exists", 2)
    end
    if k == "source" or k == "target" then
      return element(t[k])
    end
    return t[k]
  end,
  __newindex = function(self, k, v)
    host().set_rel(rawget(self, "id"), k, v)
  end,
  __eq = function(a, b)
    return rawget(a, "id") == rawget(b, "id")
  end,
  __tostring = function(self)
    local t = host().get_rel(rawget(self, "id"))
    if not t then
      return "deleted relationship " .. rawget(self, "id")
    end
    return "relationship " .. t.source_path .. " -> " .. t.target_path
  end,
}

relationship = function(id)
  return setmetatable({ id = id }, RelationshipMT)
end

local WorkspaceMT = {
  __index = function(_, k)
    return host().workspace()[k]
  end,
  __newindex = function(_, k, v)
    host().set_workspace(k, v)
  end,
}

local ctx = {}

--- The selected element or relationship, or nil.
function ctx.selection()
  local s = host().selection()
  if s == nil then
    return nil
  elseif s.type == "element" then
    return element(s.id)
  else
    return relationship(s.id)
  end
end

--- The system, container or component whose diagram is shown, or nil on the landscape.
function ctx.focus()
  local id = host().focus()
  return id and element(id)
end

--- An element by id, unique name, or path like "Shop/Store API"; nil if none.
function ctx.get(ref)
  local t = host().get(id_of(ref))
  return t and element(t.id)
end

--- Elements, optionally filtered: { kind = "container", parent = el, name = "api", external = true }.
function ctx.elements(filter)
  filter = filter or {}
  if filter.parent then
    filter.parent = id_of(filter.parent)
  end
  local out = {}
  for _, t in ipairs(host().elements(filter)) do
    out[#out + 1] = element(t.id)
  end
  return out
end

--- All relationships, or those of one element (including the ones inside it).
function ctx.relationships(of)
  local out = {}
  for _, t in ipairs(host().relationships(of and id_of(of))) do
    out[#out + 1] = relationship(t.id)
  end
  return out
end

--- Adds an element. kind: "person", "system", "container", "component" or "code".
--- opts: { parent =, description =, technology =, external =, database =, icon = }
function ctx.add(kind, name, opts)
  opts = opts or {}
  if opts.parent then
    opts.parent = id_of(opts.parent)
  end
  return element(host().add(kind, name, opts))
end

--- Connects two elements. opts: { description =, technology = }
function ctx.connect(from, to, opts)
  return relationship(host().connect(id_of(from), id_of(to), opts or {}))
end

--- Removes an element (and everything inside it) or a relationship.
function ctx.remove(x)
  host().remove(id_of(x))
end

--- Selects an element or relationship (nil clears the selection).
function ctx.select(x)
  host().select(x and id_of(x))
end

--- Shows the inside of a system, container or component (nil: the landscape).
function ctx.open(x)
  host().open(x and id_of(x))
end

--- Shows a message at the bottom of the window.
function ctx.notify(msg)
  host().notify(tostring(msg))
end

--- Arranges the boxes of the open diagram top to bottom along the relationships.
--- Returns true when anything moved.
function ctx.layout()
  return host().layout()
end

--- Returns the model as "mermaid" (the current diagram), "dsl" or "json".
--- With a path (relative to the model file), also writes it there.
function ctx.export(format, path)
  return host().export(format, path)
end

--- The workspace: name, description, path (of the file). Name and description can be set.
ctx.workspace = setmetatable({}, WorkspaceMT)

-- Called from Rust to run a command or hook.
function __c4_run(fn, ...)
  return fn(ctx, ...)
end

-- c4.notify works both while loading the config and inside commands.
local config_notify = c4.notify
c4.notify = function(msg)
  local h = rawget(_G, "__c4_host")
  if h then
    h.notify(tostring(msg))
  else
    config_notify(tostring(msg))
  end
end
