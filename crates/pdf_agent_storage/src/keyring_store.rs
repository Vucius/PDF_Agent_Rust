use crate::error::Result;
use keyring::Entry;

const LEGACY_SERVICE_NAME: &str = "ppt-agent-rust";

pub struct KeyringStore {
    service_name: String,
}

impl KeyringStore {
    pub fn new() -> Self {
        Self {
            service_name: "pdf-agent-rust".to_string(),
        }
    }

    pub fn set_api_key(&self, provider: &str, api_key: &str) -> Result<()> {
        let entry = Entry::new(&self.service_name, provider)?;
        entry.set_password(api_key)?;
        Ok(())
    }

    pub fn get_api_key(&self, provider: &str) -> Result<String> {
        let entry = Entry::new(&self.service_name, provider)?;
        match entry.get_password() {
            Ok(password) => Ok(password),
            Err(primary_err) => {
                // Backward-compatible fallback for keys saved before repo rename
                if let Ok(legacy_entry) = Entry::new(LEGACY_SERVICE_NAME, provider) {
                    if let Ok(password) = legacy_entry.get_password() {
                        return Ok(password);
                    }
                }
                Err(primary_err.into())
            }
        }
    }

    pub fn delete_api_key(&self, provider: &str) -> Result<()> {
        let entry = Entry::new(&self.service_name, provider)?;
        let res = entry.delete_password();
        if let Ok(legacy_entry) = Entry::new(LEGACY_SERVICE_NAME, provider) {
            let _ = legacy_entry.delete_password();
        }
        res?;
        Ok(())
    }
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new()
    }
}
