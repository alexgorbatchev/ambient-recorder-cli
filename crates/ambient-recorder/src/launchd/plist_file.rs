use super::Agent;
use crate::{Context, Error, Result, service_info};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use tokio_util::sync::CancellationToken;

pub(super) fn path_value(path: &Path) -> Result<plist::Value> {
    path.to_str()
        .map(|s| s.into())
        .ok_or_else(|| Error::Invalid("launchd property-list paths must be valid UTF-8".into()))
}
pub(super) fn create_directory(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    Ok(())
}
/// Encode with ordered keys and a final newline, matching the native writer.
pub fn encode(value: &plist::Value) -> Result<Vec<u8>> {
    let mut value = value.clone();
    sort(&mut value);
    let mut data = Vec::new();
    value.to_writer_xml(&mut data)?;
    if data.last() != Some(&b'\n') {
        data.push(b'\n');
    }
    Ok(data)
}
fn sort(value: &mut plist::Value) {
    match value {
        plist::Value::Dictionary(fields) => {
            fields.sort_keys();
            fields.values_mut().for_each(sort);
        }
        plist::Value::Array(values) => values.iter_mut().for_each(sort),
        _ => {}
    }
}
pub(super) fn create(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| {
            if path.exists() {
                "service already installed; use service restart, or service uninstall before reinstalling".into()
            } else {
                "create service file".into()
            }
        })?;
    if let Err(error) = file.write_all(data).and_then(|()| file.sync_all()) {
        drop(file);
        let mut errors = vec![Error::Context {
            context: "write service file".into(),
            source: Box::new(error.into()),
        }];
        if let Err(cleanup) = fs::remove_file(path) {
            errors.push(cleanup.into());
        }
        return crate::join(errors);
    }
    Ok(())
}
impl Agent {
    pub(super) async fn read_configuration(
        &self,
        token: &CancellationToken,
    ) -> Result<plist::Value> {
        let read = async {
            if !self.installed()? {
                return Err(Error::Invalid("service is not installed".into()));
            }
            let bytes = tokio::fs::read(&self.plist)
                .await
                .context("read service configuration")?;
            plist::Value::from_reader(std::io::Cursor::new(bytes))
                .context("decode service configuration")
        };
        tokio::select! {biased;
            _=token.cancelled()=>Err(Error::Cancelled),
            result=tokio::time::timeout(std::time::Duration::from_secs(1),read)=>result
                .map_err(|_|std::io::Error::new(std::io::ErrorKind::TimedOut,"timed out"))
                .context("read service configuration")
                .flatten(),
        }
    }
    pub async fn refresh(&self, token: &CancellationToken) -> Result<bool> {
        let mut value = self.read_configuration(token).await?;
        let fields = value
            .as_dictionary_mut()
            .ok_or_else(|| Error::Invalid("service configuration must be a dictionary".into()))?;
        let args=fields.get_mut("ProgramArguments").and_then(plist::Value::as_array_mut).filter(|a|!a.is_empty()&&a.iter().all(|v|v.as_string().is_some())).ok_or_else(||Error::Invalid("service has no valid executable arguments; reinstall with service uninstall and service install".into()))?;
        let binary = path_value(&self.binary)?;
        let mut changed = args[0] != binary;
        args[0] = binary.clone();
        if let Some(program) = fields.get_mut("Program") {
            changed |= *program != binary;
            *program = binary;
        }
        if !fields.contains_key("EnvironmentVariables") {
            fields.insert(
                "EnvironmentVariables".into(),
                plist::Value::Dictionary(plist::Dictionary::new()),
            );
        }
        let env = fields
            .get_mut("EnvironmentVariables")
            .and_then(plist::Value::as_dictionary_mut)
            .ok_or_else(|| Error::Invalid("service environment must be a dictionary".into()))?;
        let socket = path_value(&service_info::socket_path(&self.plist))?;
        changed |= env.get(service_info::ENVIRONMENT) != Some(&socket);
        env.insert(service_info::ENVIRONMENT.into(), socket);
        if changed {
            let data = encode(&value)?;
            let mut temporary = tempfile::Builder::new()
                .prefix(".ambient-recorder-")
                .suffix(".plist")
                .tempfile_in(self.plist.parent().expect("absolute service file parent"))?;
            let file = temporary.as_file_mut();
            file.write_all(&data)
                .and_then(|()| file.sync_all())
                .and_then(|()| {
                    temporary
                        .persist(&self.plist)
                        .map(drop)
                        .map_err(|error| error.error)
                })
                .context("update installed service")?;
        }
        Ok(changed)
    }
}
