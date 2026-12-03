use tangible_objects_model::RegistrationError;

/// Reply channel of a [`crate::ControlCommand`] variant - the sending
/// half the runtime resolves with the engine operation's result.
///
/// `E` defaults to [`RegistrationError`], the rejection type every
/// registration-flavored command answers with.
pub type Reply<T, E = RegistrationError> = smearor_commons_daemon::Reply<T, E>;

/// The receiving half of a command's [`Reply`] channel - what the
/// `ControlCommand::*` constructors hand back to the caller.
pub type ReplyReceiver<T, E = RegistrationError> = smearor_commons_daemon::ReplyReceiver<T, E>;
