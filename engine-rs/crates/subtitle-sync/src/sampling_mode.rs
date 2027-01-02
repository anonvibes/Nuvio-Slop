/// How much of the film is read ahead of playback for dialogue samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioSamplingMode {
    Off,
    Low,
    High,
}

impl AudioSamplingMode {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Low => "LOW",
            Self::High => "HIGH",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "OFF" => Some(Self::Off),
            "LOW" => Some(Self::Low),
            "HIGH" => Some(Self::High),
            _ => None,
        }
    }
}
