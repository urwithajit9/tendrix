//! The OpenAPI 3.1 document, served at `/local/v1/openapi.json` (CLD-030).
//!
//! Generated from the handlers rather than written by hand, so it cannot
//! describe an endpoint that does not exist or miss one that does — the usual
//! fate of a hand-maintained document, and a particularly bad one here,
//! because the Home Assistant integration and the app are written against it.

use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Tendrix local API",
        description = "The Grove Hub's local REST API (HUB-060…063). Same resource model as Canopy, under /local/v1.",
        license(name = "Apache-2.0 OR MIT"),
    ),
    components(schemas(
        crate::dto::Site,
        crate::dto::Zone,
        crate::dto::ZoneMode,
        crate::dto::ZoneStateView,
        crate::dto::Window,
        crate::dto::Safety,
        crate::dto::AlarmView,
        crate::dto::Device,
        crate::dto::Point,
        crate::dto::Event,
        crate::dto::Profile,
        crate::dto::CommandAccepted,
        crate::dto::CommandResult,
        crate::dto::CommandStatus,
        crate::dto::Health,
        crate::dto::WaterRequest,
        crate::dto::ModeRequest,
        crate::dto::HoldRequest,
        crate::dto::ResetRequest,
        crate::dto::AwayRequest,
        crate::problem::Problem,
    )),
    modifiers(&BearerAuth),
    tags(
        (name = "site", description = "The site, its zones and its safety state"),
        (name = "commands", description = "Requests. Heartwood decides; the result arrives as an Action (CLD-031)"),
        (name = "history", description = "Readings and events from Rings"),
    )
)]
#[derive(Debug)]
pub struct ApiDoc;

#[derive(Debug)]
struct BearerAuth;

impl Modify for BearerAuth {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some(
                            "A token issued when the app pairs or the Console signs in (HUB-061).",
                        ))
                        .build(),
                ),
            );
        }
    }
}
