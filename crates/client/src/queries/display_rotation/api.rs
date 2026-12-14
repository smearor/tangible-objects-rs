//! `display_rotation()` method of [`GraphQLClient`].

use tangible_objects_model::DisplayRotation;

use crate::ClientError;
use crate::GraphQLClient;
use crate::queries::display_rotation::query::DisplayRotationQuery;

impl GraphQLClient {
    /// The surface's rendered quarter-turn (`displayRotation`
    /// query) - `Deg0` on headless daemons.
    pub async fn display_rotation(&self) -> Result<DisplayRotation, ClientError> {
        self.call_query::<DisplayRotationQuery, _, _>("displayRotation", ())
            .await
    }
}
