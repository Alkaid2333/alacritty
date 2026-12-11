use std::path::Path;

use mlua::{
    ChunkMode, Error, HookTriggers, Lua, LuaOptions, Result, StdLib, Table, Value, VmState,
};
use toml::Value as TomlValue;

const MEMORY_LIMIT: usize = 8 * 1024 * 1024;
const INSTRUCTION_INTERVAL: u32 = 10_000;
const MAX_TABLE_DEPTH: usize = 32;

pub fn deserialize(path: &Path, source: &str) -> Result<TomlValue> {
    table_value(
        config_lua()?
            .load(source)
            .set_name(path.to_string_lossy())
            .set_mode(ChunkMode::Text)
            .eval()?,
    )
}

pub fn run_hook(path: &Path, source: &str, config: &TomlValue) -> Result<TomlValue> {
    let lua = config_lua()?;
    let hook: mlua::Function =
        lua.load(source).set_name(path.to_string_lossy()).set_mode(ChunkMode::Text).eval()?;
    let input = to_lua(&lua, config, MAX_TABLE_DEPTH)?;
    table_value(hook.call(input)?)
}

fn config_lua() -> Result<Lua> {
    let libraries = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8;
    let lua = Lua::new_with(libraries, LuaOptions::default())?;
    lua.set_memory_limit(MEMORY_LIMIT)?;

    let globals = lua.globals();
    for name in ["dofile", "loadfile", "load", "print", "warn", "pcall", "xpcall", "setmetatable"] {
        globals.raw_set(name, Value::Nil)?;
    }

    let remaining = std::cell::Cell::new(100u32);
    lua.set_hook(HookTriggers::new().every_nth_instruction(INSTRUCTION_INTERVAL), move |_, _| {
        let count = remaining.get();
        if count == 0 {
            return Err(Error::runtime("configuration exceeded its instruction budget"));
        }
        remaining.set(count - 1);
        Ok(VmState::Continue)
    })?;

    Ok(lua)
}

fn table_value(value: Table) -> Result<TomlValue> {
    let mut budget = MEMORY_LIMIT;
    let value = convert(Value::Table(value), MAX_TABLE_DEPTH, &mut budget)?;
    if value.is_table() {
        Ok(value)
    } else {
        Err(Error::runtime("configuration must return a table with string keys"))
    }
}

fn to_lua(lua: &Lua, value: &TomlValue, depth: usize) -> Result<Value> {
    Ok(match value {
        TomlValue::Boolean(value) => Value::Boolean(*value),
        TomlValue::Integer(value) => Value::Integer(*value),
        TomlValue::Float(value) => Value::Number(*value),
        TomlValue::String(value) => Value::String(lua.create_string(value)?),
        TomlValue::Datetime(value) => Value::String(lua.create_string(value.to_string())?),
        TomlValue::Array(values) if depth > 0 => {
            let table = lua.create_table_with_capacity(values.len(), 0)?;
            for (index, value) in values.iter().enumerate() {
                table.raw_set(index + 1, to_lua(lua, value, depth - 1)?)?;
            }
            Value::Table(table)
        },
        TomlValue::Table(values) if depth > 0 => {
            let table = lua.create_table_with_capacity(0, values.len())?;
            for (key, value) in values {
                table.raw_set(key.as_str(), to_lua(lua, value, depth - 1)?)?;
            }
            Value::Table(table)
        },
        _ => return Err(Error::runtime("Lua configuration table nesting limit exceeded")),
    })
}

fn convert(value: Value, depth: usize, budget: &mut usize) -> Result<TomlValue> {
    // Count repeated references as separate values since TOML has no references.
    spend(budget, std::mem::size_of::<TomlValue>())?;
    Ok(match value {
        Value::Boolean(value) => TomlValue::Boolean(value),
        Value::Integer(value) => TomlValue::Integer(value),
        Value::Number(value) => TomlValue::Float(value),
        Value::String(value) => {
            spend(budget, value.as_bytes().len())?;
            TomlValue::String(value.to_str()?.to_owned())
        },
        Value::Table(table) if depth > 0 => {
            let mut fields = toml::Table::new();
            let mut items = Vec::new();
            for pair in table.pairs::<Value, Value>() {
                let (key, value) = pair?;
                match key {
                    Value::String(key) if items.is_empty() => {
                        spend(budget, key.as_bytes().len())?;
                        fields.insert(key.to_str()?.to_owned(), convert(value, depth - 1, budget)?);
                    },
                    Value::Integer(key) if key > 0 && fields.is_empty() => {
                        items.push((key, convert(value, depth - 1, budget)?));
                    },
                    _ => return Err(Error::runtime("expected string keys or a Lua sequence")),
                }
            }
            if items.is_empty() {
                TomlValue::Table(fields)
            } else {
                items.sort_unstable_by_key(|(index, _)| *index);
                let mut array = Vec::with_capacity(items.len());
                for (index, (key, value)) in items.into_iter().enumerate() {
                    if key != index as i64 + 1 {
                        return Err(Error::runtime("Lua configuration sequence contains a hole"));
                    }
                    array.push(value);
                }
                TomlValue::Array(array)
            }
        },
        Value::Table(_) => {
            return Err(Error::runtime("Lua configuration table nesting limit exceeded"));
        },
        _ => {
            return Err(Error::runtime(format!(
                "unsupported Lua configuration value: {}",
                value.type_name()
            )));
        },
    })
}

fn spend(budget: &mut usize, bytes: usize) -> Result<()> {
    *budget = budget
        .checked_sub(bytes)
        .ok_or_else(|| Error::runtime("Lua configuration output is too large"))?;
    Ok(())
}
