//! PC boost (PcBoost.cs in version 2): games on the dedicated graphics card and "Best performance" power mode
//! while playing, with every change written down in system-changes.json so it can be undone exactly.

pub mod pc_boost;
pub mod system_changes;
mod win;

pub use pc_boost::{
    apply_gpu, begin_game, boost_test_cli, dedicated_gpu, dedicated_gpu_if_known, end_game, game_exes, has_battery, is_on_gpu, not_a_game, plugged_in,
    power_mode_name, short_gpu, undo_all, undo_cli, undo_gpu, watcher_running,
};
pub use system_changes::SystemChanges;
