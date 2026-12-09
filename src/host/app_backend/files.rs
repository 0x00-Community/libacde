use super::{error, inside, relative};
use crate::host::binding::{Error, Later, Value};
use cap_std::fs::Dir;
use std::path::{Path, PathBuf};

fn target(path: String, operation: impl FnOnce(Dir, PathBuf) -> Result<Value, Error> + Send + 'static) -> Result<Value, Error> {
    let path = PathBuf::from(path);
    if !relative(&path) {
        return Err(error("data paths must be relative to the application directory"));
    }
    let dir = inside(|_, details| Ok(details.data.clone()))?;
    Ok(Value::Later(Later::new("acde-backend-data", move || {
        let dir = Dir::open_ambient_dir(dir, cap_std::ambient_authority()).map_err(error)?;
        operation(dir, path)
    })))
}

crate::host::binding::natives! { pub(super) FILES:
    "readData" => fn read(args) {
        target(args.string(0), |dir, path| {
            use std::io::Read;
            let file = dir.open(&path).map_err(error)?;
            if !file.metadata().map_err(error)?.is_file() { return Err(error("readData needs a regular file")); }
            let mut bytes = Vec::new();
            file.take(super::MAX_FILE as u64 + 1).read_to_end(&mut bytes).map_err(error)?;
            if bytes.len() > super::MAX_FILE { return Err(error("the data file is too large")); }
            Ok(bytes.into())
        })
    }
    "writeData" => fn write(args) {
        let data = args.bytes(1).ok_or_else(|| error("writeData needs bytes"))?;
        if data.len() > super::MAX_FILE { return Err(error("the data file is too large")); }
        target(args.string(0), move |dir, path| {
            dir.write(path, data).map_err(error)?;
            Ok(Value::Undefined)
        })
    }
    "makeDataDirectory" => fn make(args) {
        target(args.string(0), |dir, path| {
            dir.create_dir_all(path).map_err(error)?;
            Ok(Value::Undefined)
        })
    }
    "listData" => fn list(args) {
        let path = args.string(0);
        let list = |dir: Dir, path: PathBuf| {
            let mut files = dir.read_dir(path).map_err(error)?.map(|entry| {
                entry.map_err(error).and_then(|entry| entry.file_name().into_string().map_err(|_| error("non-Unicode data file name")))
            }).collect::<Result<Vec<_>, Error>>()?;
            files.sort();
            Ok(files.into())
        };
        if Path::new(&path) == Path::new(".") || path.is_empty() {
            let base = inside(|_, details| Ok(details.data.clone()))?;
            return Ok(Value::Later(Later::new("acde-backend-data", move || {
                let dir = Dir::open_ambient_dir(base, cap_std::ambient_authority()).map_err(error)?;
                list(dir, PathBuf::from("."))
            })));
        }
        target(path, list)
    }
}
