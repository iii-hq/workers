//! An agent may load a different mode on resume, or change it between
//! messages. Only this turn's ACP reply can confirm the chat's mode.
use super::{Failure, Live, OptionValue, Profile, Turn, config_params};
use crate::gateway::profile::Asking;

impl Turn {
    pub(super) fn asking(&self) -> Option<Asking> {
        Profile::asking(&self.entry)
    }

    pub(super) fn asking_now(&self) -> Option<Asking> {
        let mut ask = self.asking().filter(|_| self.row.asks_from_start)?;
        ask.mode = self.stricter.unwrap_or(ask.mode);
        Some(ask)
    }

    fn unconfirmed(&self, mode: &str) -> Failure {
        Failure::Other(format!(
            "{} did not confirm its “{mode}” mode, so it did not get the message.",
            self.entry.name
        ))
    }

    async fn confirm_option(
        &mut self,
        live: &mut Live,
        id: &str,
        value: &str,
    ) -> Result<(), Failure> {
        let setting = format!("{id} = {value}");
        let params = config_params(live, id, value).ok_or_else(|| self.unconfirmed(&setting))?;
        if !self
            .set(live, "session/set_config_option", params, Some(id))
            .await
            .map_err(|_| self.unconfirmed(&setting))?
        {
            return Err(self.unconfirmed(&setting));
        }
        Ok(())
    }

    pub(super) async fn confirm_mode(
        &mut self,
        live: &mut Live,
        ask: Asking,
    ) -> Result<(), Failure> {
        if let Some(id) = ask.disable {
            if !matches!(
                live.values.listed(id),
                Some((_, Some(OptionValue::Bool(_))))
            ) {
                return Err(self.unconfirmed("auto-approve off"));
            }
            self.confirm_option(live, id, "false").await?;
            if !off(live, id) {
                return Err(self.unconfirmed("auto-approve off"));
            }
        }
        let option = live
            .values
            .mode()
            .filter(|option| option.values.iter().any(|(id, _)| id == ask.mode))
            .ok_or_else(|| self.unconfirmed(ask.mode))?;
        self.confirm_option(live, &option.id, ask.mode).await?;
        self.check_mode(live, ask)
    }

    pub(super) fn check_mode(&self, live: &Live, ask: Asking) -> Result<(), Failure> {
        if ask.disable.is_some_and(|id| !off(live, id)) {
            return Err(self.unconfirmed("auto-approve off"));
        }
        if live.values.mode().is_some_and(|option| {
            live.values.is_config_option(&option.id)
                && option.current.as_deref() == Some(ask.mode)
                && option.values.iter().any(|(id, _)| id == ask.mode)
        }) {
            Ok(())
        } else {
            Err(self.unconfirmed(ask.mode))
        }
    }
}

fn off(live: &Live, id: &str) -> bool {
    live.values.listed(id).and_then(|(_, value)| value) == Some(OptionValue::Bool(false))
}
