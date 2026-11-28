use flyweight::core::app_settings::AppSettings;
use flyweight::core::formatting::{CliArgs, CliMode};
use flyweight::core::shell_menu::ShellMenu;
use flyweight::core::single_instance::SingleInstance;
use flyweight::ui::main_window;
use gtk4::gio;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

const INSTANCE_ID: &str = "flyweight";

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let cli = CliArgs::parse(&raw_args);
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "flyweight".into());

    if cli.mode == CliMode::Install {
        let settings = AppSettings::load(&AppSettings::default_path());
        if let Err(e) = ShellMenu::install(&exe, &settings.custom_presets, &ShellMenu::data_home()) {
            eprintln!("Failed to install desktop integration: {e}");
            std::process::exit(1);
        }
        return;
    }

    if cli.mode == CliMode::Uninstall {
        let _ = ShellMenu::uninstall(&ShellMenu::data_home());
        return;
    }

    let mut instance = SingleInstance::new(INSTANCE_ID);
    for _ in 0..3 {
        if instance.try_become_primary() {
            break;
        }
        if SingleInstance::send(INSTANCE_ID, &cli.to_message(), 5000) {
            return;
        }
    }

    let app = gtk4::Application::builder()
        .application_id("com.getflyweight.app")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let cli_slot = RefCell::new(Some(cli));
    let inst_slot = Rc::new(RefCell::new(instance));

    app.connect_activate(move |app| {
        if let Some(cli) = cli_slot.borrow_mut().take() {
            main_window::build_and_present(app, cli, Rc::clone(&inst_slot));
        }
    });

    // Pass empty argv so GTK doesn't reject Flyweight's --level/--preset/--trim flags.
    let exit_code = app.run_with_args::<&str>(&[]);
    std::process::exit(exit_code.value());
}
