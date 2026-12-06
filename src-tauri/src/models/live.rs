use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StreamCodeData {
    pub rtmp1: StreamProtocol,
    pub rtmp2: StreamProtocol,
    pub srt: StreamProtocol,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StreamProtocol {
    pub addr: String,
    pub code: String,
}

/// Ordered so the UI shows partitions in the same order as Bilibili does.
pub type PartitionMap = IndexMap<String, IndexMap<String, u64>>;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RoomProfile {
    pub title: String,
    pub area_name: Vec<String>,
    pub announcement: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StartLiveResponse {
    pub code: i32,
    pub data: Option<StreamCodeData>,
    pub qr: Option<String>,
    pub msg: Option<String>,
}
