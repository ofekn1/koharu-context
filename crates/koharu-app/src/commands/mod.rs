pub(crate) mod agent;
pub(crate) mod canvas;
pub(crate) mod editing;
pub(crate) mod fonts;
pub(crate) mod import;
pub(crate) mod lifecycle;
pub(crate) mod output;
pub(crate) mod preferences;
pub(crate) mod processing;
pub(crate) mod project;
// Fork: the series home's, stage 2's and Send's commands, the Read tool's, the MCP server's, the
// second OCR engine's, the History panel's, and a series chapter's export.
pub(crate) mod add_block;
pub(crate) mod ask;
pub(crate) mod chapter;
pub(crate) mod export;
pub(crate) mod gallery;
pub(crate) mod history;
pub(crate) mod mcp;
pub(crate) mod second_reading;
pub(crate) mod series;
pub(crate) mod text_tools;

use parking_lot::Mutex;
use serde::Serialize;
use specta::Type;
use tauri::ipc::{Channel, IpcResponse};

#[derive(Debug, Type)]
#[specta(transparent)]
pub(crate) struct Error(#[specta(type = String)] anyhow::Error);

impl<E> From<E> for Error
where
    E: Into<anyhow::Error>,
{
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl Serialize for Error {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&format!("{:#}", self.0))
    }
}

pub(crate) trait ChannelExt<T> {
    fn publish(&self, value: T);
}

impl<T: IpcResponse> ChannelExt<T> for Mutex<Option<Channel<T>>> {
    fn publish(&self, value: T) {
        let mut channel = self.lock();
        if channel
            .as_ref()
            .is_some_and(|channel| channel.send(value).is_err())
        {
            channel.take();
        }
    }
}

pub fn bindings() -> tauri_specta::Builder<tauri_runtime_cef::CefRuntime> {
    use tauri_specta::{Builder, ErrorHandlingMode, collect_commands};

    Builder::new()
        .commands(collect_commands![
            agent::get_agent_status,
            agent::login_agent,
            agent::logout_agent,
            agent::save_agent_config,
            agent::run_agent,
            agent::cancel_agent,
            lifecycle::subscribe,
            lifecycle::get_project,
            lifecycle::get_pages,
            lifecycle::get_page,
            lifecycle::list_projects,
            lifecycle::create_project,
            lifecycle::open_project,
            lifecycle::delete_project,
            lifecycle::close_project,
            lifecycle::import,
            lifecycle::select_page,
            editing::rename_page,
            editing::delete_pages,
            editing::move_page,
            editing::set_source_text,
            editing::set_translation,
            editing::set_typography,
            editing::set_geometry,
            editing::set_visibility,
            editing::delete_layers,
            editing::copy_blocks,
            editing::paste_blocks,
            editing::move_layer,
            editing::undo,
            editing::redo,
            processing::process,
            processing::stop_job,
            output::export,
            output::get_thumbnail,
            output::get_original_page,
            fonts::get_fonts,
            fonts::get_font_preview,
            preferences::save_preferences,
            preferences::get_preferences,
            preferences::get_translation_models,
            canvas::get_canvas_manifest,
            canvas::get_canvas_resource,
            canvas::prepare_canvas_page,
            canvas::get_canvas_page_manifest,
            canvas::get_canvas_page_resource,
            canvas::add_point_text,
            canvas::add_text_box,
            canvas::commit_paint,
            canvas::commit_erase,
            canvas::commit_transform,
            canvas::commit_inpaint,
            // Fork: the removal mask Remove shows.
            canvas::get_removal_mask_key,
            canvas::get_removal_mask,
            // Fork: the series home's commands.
            series::list_series,
            series::get_series,
            series::pick_series_file,
            series::create_series,
            series::save_series_title,
            series::save_series_notes,
            series::set_series_text_sent,
            series::set_series_fonts,
            series::read_series,
            series::save_series_cast,
            series::get_sfx_glossary,
            series::save_sfx_glossary,
            series::add_series_not_name,
            series::export_series_csv,
            series::read_series_csv,
            series::pick_series_cover,
            series::get_series_cover,
            series::add_series_chapter,
            series::pick_chapter_batch,
            series::add_series_chapters,
            series::move_project_to_series,
            series::open_series_chapter,
            series::get_series_deleting,
            series::delete_series_chapter,
            series::rename_series_chapter,
            series::delete_series,
            series::back_up_series,
            series::restore_series,
            export::export_series_chapters,
            // Fork: stage 2's commands, the tags, and Send's.
            chapter::get_chapter_tags,
            chapter::set_block_tags,
            chapter::review_chapter,
            chapter::leave_block_note,
            chapter::clear_block_flag,
            chapter::answer_block_flag,
            chapter::get_chapter_fonts,
            chapter::preview_series_fonts,
            chapter::apply_series_fonts,
            chapter::get_block_crop,
            chapter::get_chapter_send,
            chapter::set_series_english,
            chapter::list_send_models,
            chapter::list_model_switches,
            chapter::set_send_model_shown,
            chapter::get_default_send_model,
            chapter::set_default_send_model,
            chapter::get_send_settings,
            chapter::save_send_settings,
            chapter::estimate_chapter_send,
            chapter::get_openrouter_spend,
            chapter::send_chapter,
            ask::get_ask_lines,
            ask::list_asks,
            ask::open_ask,
            ask::estimate_ask,
            ask::send_model_reads_images,
            ask::ask,
            ask::use_version,
            ask::set_ask_undone,
            ask::preview_version,
            chapter::stop_send,
            chapter::get_send_progress,
            chapter::get_translate_model,
            chapter::load_translate_model,
            chapter::unload_translate_model,
            chapter::get_local_model,
            chapter::get_local_server,
            chapter::send_model_turns_off,
            chapter::load_local_model,
            chapter::unload_local_model,
            chapter::plan_chapter_write,
            chapter::write_chapter_run,
            text_tools::find_lines,
            text_tools::apply_line_edits,
            text_tools::export_script,
            text_tools::read_script,
            // Fork: the Read tool's command.
            add_block::read_box,
            // Fork: the MCP server's settings.
            mcp::get_mcp_status,
            mcp::save_mcp_settings,
            mcp::new_mcp_token,
            // Fork: the Chapter tab's History panel (chapter history, phase 3).
            history::chapter_history,
            history::history_entry,
            history::revert,
            history::restore_to,
            // Fork: the gallery's switch, Settings' sign-ins and Add chapter's From a site.
            gallery::get_gallery,
            gallery::set_gallery,
            gallery::list_sites,
            gallery::sign_in_site,
            gallery::close_sign_in,
            gallery::get_account,
            gallery::sign_out_site,
            gallery::list_site_chapters,
            gallery::add_site_chapter,
            gallery::check_site_chapters,
            gallery::link_series_site,
            gallery::open_site_check,
            gallery::stop_site_chapter,
            gallery::search_site,
            gallery::browse_site,
            gallery::get_site_cover,
            gallery::create_site_series,
        ])
        .disable_serde_phases()
        .error_handling(ErrorHandlingMode::Throw)
}
