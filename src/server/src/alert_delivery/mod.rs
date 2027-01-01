//! Application notification presentation shared by every delivery transport.
mod linked;
pub use linked::LinkedAlertDelivery;

#[cfg(test)]
mod tests;
