mod client;
mod mapper;

pub use self::client::{CfFileDetail, CfModDetail, CurseForgeClient};
pub use self::mapper::{
    CfFileDependency, CfFileHash, CfFileRaw, build_curseforge_download_page_url,
    cf_file_detail_to_version_dto, cf_file_raw_to_detail, loader_to_cf_enum,
    sanitize_curseforge_external_url,
};
