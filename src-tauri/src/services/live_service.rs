use crate::models::live::{
    PartitionMap, RoomProfile, StartLiveResponse, StreamCodeData, StreamProtocol,
};
use crate::services::bili_api::{api_msg, BiliApi};
use crate::services::config_store::ConfigStore;
use crate::state::SessionState;
use anyhow::Result;

const DEFAULT_AREA_ID: u64 = 235;

pub struct LiveService {
    partition_map: PartitionMap,
}

impl LiveService {
    pub fn new() -> Self {
        Self {
            partition_map: PartitionMap::new(),
        }
    }

    pub async fn refresh_partitions(&mut self, api: &BiliApi) -> Result<()> {
        let res = api.get_area_list().await?;
        if res["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(anyhow::anyhow!("获取分区列表失败"));
        }
        let data = res["data"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("分区数据格式错误"))?;
        self.partition_map.clear();
        for area in data {
            let name = area["name"].as_str().unwrap_or("").to_string();
            let mut sub_map = indexmap::IndexMap::new();
            if let Some(list) = area["list"].as_array() {
                for sub in list {
                    let sub_name = sub["name"].as_str().unwrap_or("").to_string();
                    let id = sub["id"]
                        .as_u64()
                        .or_else(|| sub["id"].as_str().and_then(|s| s.parse().ok()))
                        .unwrap_or(0);
                    if id > 0 {
                        sub_map.insert(sub_name, id);
                    }
                }
            }
            self.partition_map.insert(name, sub_map);
        }
        Ok(())
    }

    pub fn get_partitions(&self) -> PartitionMap {
        self.partition_map.clone()
    }

    pub fn get_area_id(&self, p_name: &str, s_name: &str) -> Option<u64> {
        self.partition_map.get(p_name)?.get(s_name).copied()
    }

    pub async fn start_live(
        &mut self,
        api: &BiliApi,
        session: &mut SessionState,
        config: &mut ConfigStore,
        p_name: Option<String>,
        s_name: Option<String>,
    ) -> Result<StartLiveResponse> {
        let room_id = session
            .room_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未登录"))?;
        let room_id_num = room_id.parse::<u64>()?;
        let csrf = session
            .csrf
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未获取CSRF"))?;

        let area_id = if let (Some(ref p), Some(ref s)) = (&p_name, &s_name) {
            if self.partition_map.is_empty() {
                self.refresh_partitions(api).await?;
            }
            // Never silently fall back to a default area: the partition list
            // may be stale, so refresh once and fail loudly if still unknown.
            match self.get_area_id(p, s) {
                Some(id) => id,
                None => {
                    self.refresh_partitions(api).await?;
                    self.get_area_id(p, s)
                        .ok_or_else(|| anyhow::anyhow!("无法识别分区: {} - {}", p, s))?
                }
            }
        } else {
            session.current_area_id.unwrap_or(DEFAULT_AREA_ID)
        };

        let res = api.start_live(room_id_num, area_id, &csrf).await?;
        let code = res["code"].as_i64().unwrap_or(-1);

        if code == 60024 {
            let qr = res["data"]["qr"].as_str().unwrap_or("").to_string();
            return Ok(StartLiveResponse {
                code: 60024,
                data: None,
                qr: Some(qr),
                msg: None,
            });
        }

        if code == 60043 {
            let mid = session.uid.unwrap_or(0);
            let qr = format!(
                "https://www.bilibili.com/blackboard/live/face-auth-middle.html?source_event=400&mid={}",
                mid
            );
            return Ok(StartLiveResponse {
                code: 60043,
                data: None,
                qr: Some(qr),
                msg: None,
            });
        }

        if code != 0 {
            let msg = api_msg(&res, "开播失败");
            return Ok(StartLiveResponse {
                code: -1,
                data: None,
                qr: None,
                msg: Some(msg),
            });
        }

        session.is_live = true;
        session.current_area_id = Some(area_id);

        let data = &res["data"];
        let rtmp = &data["rtmp"];
        let protocols = data["protocols"].as_array().cloned().unwrap_or_default();

        let rtmp1 = StreamProtocol {
            addr: rtmp["addr"].as_str().unwrap_or("").to_string(),
            code: rtmp["code"].as_str().unwrap_or("").to_string(),
        };

        let mut rtmp2 = StreamProtocol::default();
        let mut srt = StreamProtocol::default();
        for p in protocols {
            if p["protocol"].as_str() == Some("rtmp") && rtmp2.addr.is_empty() {
                rtmp2.addr = p["addr"].as_str().unwrap_or("").to_string();
                rtmp2.code = p["code"].as_str().unwrap_or("").to_string();
            }
            if p["protocol"].as_str() == Some("srt") && srt.addr.is_empty() {
                srt.addr = p["addr"].as_str().unwrap_or("").to_string();
                srt.code = p["code"].as_str().unwrap_or("").to_string();
            }
        }

        if let (Some(uid), Some(ref p), Some(ref s)) = (session.uid, p_name, s_name) {
            let uid_str = uid.to_string();
            if let Some(user) = config.data_mut().users.get_mut(&uid_str) {
                user.last_area_id = area_id;
                user.last_area_name = vec![p.clone(), s.clone()];
            }
            config.save()?;
        }

        Ok(StartLiveResponse {
            code: 0,
            data: Some(StreamCodeData { rtmp1, rtmp2, srt }),
            qr: None,
            msg: None,
        })
    }

    pub async fn stop_live(&mut self, api: &BiliApi, session: &mut SessionState) -> Result<()> {
        let room_id = session
            .room_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未登录"))?;
        let room_id_num = room_id.parse::<u64>()?;
        let csrf = session
            .csrf
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未获取CSRF"))?;

        let res = api.stop_live(room_id_num, &csrf).await?;
        if res["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(anyhow::anyhow!("停播失败: {}", api_msg(&res, "未知错误")));
        }
        session.is_live = false;
        Ok(())
    }

    pub async fn update_title(
        api: &BiliApi,
        session: &SessionState,
        config: &mut ConfigStore,
        title: &str,
    ) -> Result<()> {
        let room_id = session
            .room_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未登录"))?;
        let room_id_num = room_id.parse::<u64>()?;
        let csrf = session
            .csrf
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未获取CSRF"))?;

        let res = api.update_title(room_id_num, title, &csrf).await?;
        if res["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(anyhow::anyhow!("{}", api_msg(&res, "更新标题失败")));
        }

        if let Some(uid) = session.uid {
            let uid_str = uid.to_string();
            if let Some(user) = config.data_mut().users.get_mut(&uid_str) {
                user.last_title = title.to_string();
            }
            config.save()?;
        }
        Ok(())
    }

    pub async fn update_area(
        &mut self,
        api: &BiliApi,
        session: &mut SessionState,
        config: &mut ConfigStore,
        p_name: &str,
        s_name: &str,
    ) -> Result<()> {
        if self.partition_map.is_empty() {
            self.refresh_partitions(api).await?;
        }
        let area_id = self
            .get_area_id(p_name, s_name)
            .ok_or_else(|| anyhow::anyhow!("无效分区"))?;
        let room_id = session
            .room_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未登录"))?;
        let room_id_num = room_id.parse::<u64>()?;
        let csrf = session
            .csrf
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未获取CSRF"))?;

        let res = api.update_area(room_id_num, area_id, &csrf).await?;
        if res["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(anyhow::anyhow!("{}", api_msg(&res, "更新分区失败")));
        }

        session.current_area_id = Some(area_id);
        session.current_area_names = vec![p_name.to_string(), s_name.to_string()];

        if let Some(uid) = session.uid {
            let uid_str = uid.to_string();
            if let Some(user) = config.data_mut().users.get_mut(&uid_str) {
                user.last_area_id = area_id;
                user.last_area_name = vec![p_name.to_string(), s_name.to_string()];
            }
            config.save()?;
        }
        Ok(())
    }

    pub async fn update_announcement(
        api: &BiliApi,
        session: &SessionState,
        config: &mut ConfigStore,
        content: &str,
    ) -> Result<()> {
        let room_id = session
            .room_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未登录"))?;
        let room_id_num = room_id.parse::<u64>()?;
        let uid = session.uid.ok_or_else(|| anyhow::anyhow!("未登录"))?;
        let csrf = session
            .csrf
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未获取CSRF"))?;

        let res = api
            .update_room_news(room_id_num, uid, content, &csrf)
            .await?;
        if res["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(anyhow::anyhow!("{}", api_msg(&res, "更新公告失败")));
        }

        if let Some(user) = config.data_mut().users.get_mut(&uid.to_string()) {
            user.last_announcement = content.to_string();
        }
        config.save()?;
        Ok(())
    }

    /// Read the room's current title, area and announcement from Bilibili
    /// and store them as the user's last-used values.
    pub async fn sync_room_profile(
        &mut self,
        api: &BiliApi,
        session: &mut SessionState,
        config: &mut ConfigStore,
    ) -> Result<RoomProfile> {
        let room_id = session
            .room_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("未登录"))?;
        let room_id_num = room_id.parse::<u64>()?;
        let uid = session.uid.ok_or_else(|| anyhow::anyhow!("未登录"))?;

        let info = api.get_room_info(room_id_num).await?;
        if info["code"].as_i64().unwrap_or(-1) != 0 {
            return Err(anyhow::anyhow!("{}", api_msg(&info, "获取直播间信息失败")));
        }
        let room = &info["data"];
        let mut profile = RoomProfile {
            title: room["title"].as_str().unwrap_or("").to_string(),
            ..Default::default()
        };
        let area_id = room["area_id"]
            .as_u64()
            .or_else(|| room["area_id"].as_str().and_then(|s| s.parse().ok()))
            .filter(|id| *id > 0);
        let parent = room["parent_area_name"].as_str().unwrap_or("");
        let area = room["area_name"].as_str().unwrap_or("");
        if !parent.is_empty() && !area.is_empty() {
            profile.area_name = vec![parent.to_string(), area.to_string()];
        }

        // The announcement is optional: a failure here should not hide the
        // title/area we already have.
        match api.get_room_news(room_id_num, uid).await {
            Ok(news) if news["code"].as_i64() == Some(0) => {
                profile.announcement = news["data"]["content"].as_str().unwrap_or("").to_string();
            }
            Ok(news) => tracing::warn!("获取主播公告失败: {}", api_msg(&news, "未知错误")),
            Err(e) => tracing::warn!("获取主播公告失败: {}", e),
        }

        if let Some(id) = area_id {
            session.current_area_id = Some(id);
            session.current_area_names = profile.area_name.clone();
        }
        if let Some(user) = config.data_mut().users.get_mut(&uid.to_string()) {
            user.last_title = profile.title.clone();
            user.last_announcement = profile.announcement.clone();
            if let Some(id) = area_id {
                user.last_area_id = id;
                user.last_area_name = profile.area_name.clone();
            }
        }
        config.save()?;
        Ok(profile)
    }
}
