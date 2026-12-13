use crate::FrameCount;
use crate::Owner;
use crate::PatternId;
use crate::PatternName;
use crate::PinCount;
use crate::PinPositions;
use crate::StageName;
use crate::TangiblePattern;
#[cfg(feature = "cynic")]
use crate::schema;
use serde::Deserialize;
use serde::Serialize;
#[cfg(feature = "async-graphql")]
use smearor_commons_geometry::Millimeters;

/// Static info about a loaded figure profile for query-style responses.
///
/// Carried by [`crate::EngineHandle`]; profiles are static for a session and
/// therefore live on the handle rather than in the per-frame snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "async-graphql", derive(async_graphql::SimpleObject))]
#[cfg_attr(feature = "async-graphql", graphql(complex))]
pub struct ProfileInfo {
    /// Runtime pattern ID assigned when the profile was loaded.
    #[serde(alias = "pattern_id")]
    pub pattern_id: PatternId,
    /// Human-readable figure name from the profile file.
    pub name: PatternName,
    /// Number of contact pins the figure must have.
    #[serde(alias = "num_points")]
    pub num_points: PinCount,
    /// The profile's reference pin geometry in millimeters - the
    /// `points` array the figure was trained/registered with, empty
    /// when the profile stores none.
    #[serde(default)]
    #[cfg_attr(feature = "async-graphql", graphql(skip))]
    pub points: PinPositions,
    /// Owning application for runtime registrations; `None` for
    /// statically loaded profiles.
    pub owner: Option<Owner>,
    /// Whether a partial match may spawn this figure
    /// (SPAWN_AS_PARTIAL.md).
    #[serde(alias = "spawn_on_partial")]
    pub spawn_on_partial: bool,
    /// Frames a partial spawn must hold before confirmation.
    #[serde(alias = "spawn_stability")]
    pub spawn_stability: FrameCount,
    /// Pipeline stage this pattern suppresses through
    /// (EVENT_PIPELINE.md); `None` = the general stage.
    pub stage: Option<StageName>,
    /// Whether the pattern participates in matching
    /// (`SetProfileEnabled` command) - disabled profiles stay
    /// registered but produce no matches.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

/// Default enabled state for profiles (`enabled = true`).
fn default_enabled() -> bool {
    true
}

#[cfg(feature = "zbus")]
impl zbus::Type for ProfileInfo {
    const SIGNATURE: &'static zbus::Signature = &zbus::signature!("(ustadasbtasb)");
}

impl From<&TangiblePattern> for ProfileInfo {
    fn from(pattern: &TangiblePattern) -> Self {
        Self {
            pattern_id: pattern.id,
            name: pattern.name.clone(),
            num_points: pattern.num_points,
            points: pattern.ref_points.clone().unwrap_or_default().0.into(),
            owner: None,
            spawn_on_partial: pattern.spawn_on_partial,
            spawn_stability: pattern.spawn_stability,
            stage: pattern.stage.clone(),
            enabled: pattern.enabled,
        }
    }
}

#[cfg(feature = "cynic")]
impl cynic::QueryFragment for ProfileInfo {
    type SchemaType = schema::ProfileInfo;
    type VariablesFields = ();
    const TYPE: Option<&'static str> = Some("ProfileInfo");

    /// Selects the schema fields - `points` is a flat
    /// `[Millimeters!]!` list decoded through the serde impl (the
    /// derive cannot map it onto `Vec2` pairs).
    fn query(
        builder: cynic::queries::SelectionBuilder<'_, Self::SchemaType, Self::VariablesFields>,
    ) {
        let mut builder = builder;
        let _ =
            builder.select_field::<schema::__fields::ProfileInfo::patternId, schema::PatternId>();
        let _ = builder.select_field::<schema::__fields::ProfileInfo::name, schema::PatternName>();
        let _ =
            builder.select_field::<schema::__fields::ProfileInfo::numPoints, schema::PinCount>();
        let _ = builder
            .select_field::<schema::__fields::ProfileInfo::points, Vec<schema::Millimeters>>();
        let _ =
            builder.select_field::<schema::__fields::ProfileInfo::owner, Option<schema::Owner>>();
        let _ = builder.select_field::<schema::__fields::ProfileInfo::spawnOnPartial, bool>();
        let _ = builder
            .select_field::<schema::__fields::ProfileInfo::spawnStability, schema::FrameCount>();
        let _ = builder
            .select_field::<schema::__fields::ProfileInfo::stage, Option<schema::StageName>>();
        let _ = builder.select_field::<schema::__fields::ProfileInfo::enabled, bool>();
    }
}

#[cfg(feature = "async-graphql")]
#[async_graphql::ComplexObject]
impl ProfileInfo {
    /// The reference pin geometry as flat `[x0, y0, ...]` pairs -
    /// the `RegisterPatternInput.points` wire convention.
    async fn points(&self) -> Vec<Millimeters> {
        self.points.to_flat()
    }
}
