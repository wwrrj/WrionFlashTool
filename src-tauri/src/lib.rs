pub mod config;
pub mod sdat2img;
pub mod sparse;
pub mod logger;
pub mod package;
pub mod device;
pub mod model;
pub mod gpt;
pub mod link;
pub mod relayout;
pub mod flash;
pub mod rootflash;
pub mod rootpatch;
pub mod idflash;
pub mod boardid;
pub mod expand;
pub mod rompkg;
pub mod backup;
pub mod official;
pub mod embedded;
pub mod platform_tools;
pub mod update;
pub mod cloud;
pub mod usb_driver;
pub mod commands;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            commands::inspect_package_cmd,
            commands::extract_package_cmd,
            commands::cancel_extract_cmd,
            commands::dest_free_space_cmd,
            commands::use_rom_dir_cmd,
            commands::usb_driver_status_cmd,
            commands::install_usb_driver_cmd,
            commands::inspect_backup_cmd,
            commands::get_profile,
            commands::scan_devices,
            commands::run_diagnostics_cmd,
            commands::run_flash_cmd,
            commands::wipe_data_cmd,
            commands::run_root_flash_cmd,
            commands::root_candidates_cmd,
            commands::run_root_tool_cmd,
            commands::run_id_flash_cmd,
            commands::id_candidates_cmd,
            commands::read_board_id_cmd,
            commands::board_id_fix_cmd,
            commands::get_expand_plan_cmd,
            commands::apply_expand_cmd,
            commands::list_backups_cmd,
            commands::restore_backup_cmd,
            commands::official_gpt_list_cmd,
            commands::inspect_official_gpt_cmd,
            commands::restore_official_gpt_cmd,
            commands::upgrade_official_gpt_cmd,
            commands::clean_work_dir_cmd,
            commands::open_folder_cmd,
            commands::save_backup_copy_cmd,
            commands::reveal_path_cmd,
            commands::check_update_cmd,
            commands::open_download_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("运行 Wrion FlashTool 发生错误");
}
