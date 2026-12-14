//! The lines the server itself writes into chat, for an operator to put in
//! the players' language (`[messages]`). Each default is the English the
//! server has always sent; a `{name}` in a text is filled in where it is
//! sent.

/// Every server-written chat line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ServerTexts {
    /// Before the date in the daily line.
    pub date: String,
    /// `{host}` and `{player}`.
    pub roster_mismatch: String,
    pub pin_lagged: String,
    /// `{pin}`.
    pub pin_code: String,
    /// `{pin}`.
    pub pin_validate: String,
    pub pin_not_checking: String,
    pub pin_already: String,
    pub pin_incorrect: String,
    pub pin_correct: String,
    pub pin_every_team: String,
    pub pin_no_team: String,
    pub pin_won: String,
    pub pin_lost: String,
    /// The gate's maintenance notice; `{server}`.
    pub maintenance: String,
    /// The comment a profile is given when its player saves an empty one;
    /// `{server}` is the server's name (filled at start). Empty, the default, keeps it empty.
    pub default_comment: String,
}

impl Default for ServerTexts {
    fn default() -> Self {
        Self {
            date: "Date:".into(),
            roster_mismatch: "Roster mismatch: {host} vs {player}. Player {player} cannot participate.".into(),
            pin_lagged: "Someone lagged out from the game!".into(),
            pin_code: "Your pin code: {pin}".into(),
            pin_validate: "If you want to validate the match please type !verify {pin} in the room chat channel within 1 minute."
                .into(),
            pin_not_checking: "The room is not checking pincodes at the moment.".into(),
            pin_already: "You already sent your verification pincode, no need to do that again.".into(),
            pin_incorrect: "Incorrect pincode, read your priv msg again and retry.".into(),
            pin_correct: "Pincode correct, please wait...".into(),
            pin_every_team: "Every team replied!, the lagged match will not count at all.".into(),
            pin_no_team: "None of the teams replied!, the lagged match will not count at all.".into(),
            pin_won: "The opponents didn't verify the match, you won by 3 - 0.".into(),
            pin_lost: "You failed to verify the match, the opponent team won by 3 - 0.".into(),
            maintenance: "{server} is in maintenance mode. You can try to log in later when maintenance mode is over."
                .into(),
            default_comment: String::new(),
        }
    }
}

/// `text` with each `{key}` replaced by its value.
pub fn fill(text: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(text.to_string(), |t, (k, v)| {
        t.replace(&format!("{{{k}}}"), v)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_filled() {
        let t = ServerTexts::default();
        assert_eq!(
            fill(&t.roster_mismatch, &[("host", "a"), ("player", "b")]),
            "Roster mismatch: a vs b. Player b cannot participate."
        );
    }
}
