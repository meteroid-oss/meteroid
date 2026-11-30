#[derive(Debug, thiserror::Error, PartialEq, Clone)]
pub enum DatabaseError {
    #[error("Json parsing error : {0}")]
    JsonParsingError(String),
}

/// The stable code of a refusal the dashboard tells apart from its message.
pub fn refusal_code(
    error: &error_stack::Report<meteroid_domain::errors::StoreError>,
) -> Option<&'static str> {
    use meteroid_domain::errors::EntitlementRefusal;
    use meteroid_store::repositories::resources::ResourceRefusal;
    EntitlementRefusal::of(error)
        .map(EntitlementRefusal::code)
        .or_else(|| ResourceRefusal::of(error).map(ResourceRefusal::code))
}

/// `message` as a coded refusal reads it: `<CODE>: <message>`.
pub fn coded(
    error: &error_stack::Report<meteroid_domain::errors::StoreError>,
    message: &str,
) -> String {
    match refusal_code(error) {
        Some(code) => format!("{code}: {message}"),
        None => message.to_owned(),
    }
}
