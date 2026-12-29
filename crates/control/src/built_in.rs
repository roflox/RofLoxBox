//! The controllers with a built-in mapping, whoever makes them.

use crate::mapping::{Mapping, MessageType};
use crate::{hercules, numark};

/// All of them, as they are listed.
pub fn models() -> Vec<&'static str> {
    numark::MODELS.into_iter().chain(hercules::MODELS).collect()
}

/// The mapping for the controller on `port`, if it is a known one.
pub fn mapping_for(port: &str) -> Option<Mapping> {
    numark::mapping_for(port).or_else(|| hercules::mapping_for(port))
}

/// The message asking the controller on `port` for its control positions.
pub fn status_request(port: &str) -> Option<Vec<u8>> {
    numark::status_request(port).or_else(|| hercules::status_request(port))
}

/// For a controller with coloured lights: the value that lights the one at
/// (type, channel, number) in its colour, if it has one.
pub fn light_colors(port: &str) -> Option<fn(MessageType, u8, u8) -> Option<u8>> {
    hercules::light_colors(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_listed_has_a_mapping_of_its_own() {
        let mappings: Vec<Mapping> =
            models().iter().map(|m| mapping_for(m).unwrap().renamed("")).collect();
        for (i, mapping) in mappings.iter().enumerate() {
            assert!(!mappings[i + 1..].contains(mapping));
        }
        assert!(mapping_for("DDJ-GRV6").is_none());
    }
}
