// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use std::path::PathBuf;

use ocx_console::progress::ProgressManager;

use super::options::SyncOptions;
use crate::error::MirrorError;

#[derive(clap::Args)]
pub struct Check {
    /// Path to the mirror spec YAML file
    pub spec: PathBuf,

    #[clap(flatten)]
    pub options: SyncOptions,
}

impl Check {
    pub async fn execute(&self, printer: &ocx_console::DataInterface) -> Result<(), MirrorError> {
        // A build spec (cargo or command) has no sync path; `check` plans it
        // through the same function `pipeline plan` runs, so the refusals are
        // identical.
        let spec = crate::spec::load_spec(&self.spec).await?;
        if spec.build_kind().is_some() {
            // `plan` takes no version selection, so refuse the flags rather than ignore them.
            if !self.options.version.is_empty() || self.options.latest {
                return Err(MirrorError::SpecUsageError(
                    "`--version` and `--latest` do not apply to a build spec: select versions with `versions:` in the spec".into(),
                ));
            }
            let spec_dir = super::pipeline::prepare::absolute_spec_dir(&self.spec)?;
            let locks_dir = std::path::PathBuf::from(super::pipeline::plan::DEFAULT_LOCKS_DIR);
            let report = super::pipeline::plan::build_plan_report(&spec, &spec_dir, &locks_dir).await?;
            match self.options.format {
                super::options::OutputFormat::Json => printer
                    .print_json(&report)
                    .map_err(|e| MirrorError::ExecutionFailed(vec![format!("failed to serialize plan: {e}")]))?,
                super::options::OutputFormat::Plain => super::pipeline::plan::print_plan_plain(&report),
            }
            return Ok(());
        }
        let mut options = self.options.clone();
        options.dry_run = true;
        let sync = super::sync::Sync {
            spec: self.spec.clone(),
            options,
        };
        // Dry-run never renders progress; pass a disabled manager.
        sync.execute(printer, &ProgressManager::disabled()).await
    }
}

#[cfg(test)]
mod tests;
