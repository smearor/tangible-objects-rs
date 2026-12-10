//! `gui` - shows or hides the daemon-embedded GUI window.

use tangible_objects_client::ClientError;
use tangible_objects_client::GraphQLClient;

use crate::args::GuiArgs;
use crate::args::GuiCommand;

/// `gui show|hide` - maps onto `setGuiVisible`; a no-op on headless
/// daemons. The device loop, filter proxy and interfaces keep
/// running either way.
pub(crate) async fn gui(client: &GraphQLClient, args: &GuiArgs) -> Result<(), ClientError> {
    client
        .set_gui_visible(matches!(args.command, GuiCommand::Show))
        .await?;
    Ok(())
}
