use dioxus::prelude::*;

/// The pixel-art beet mark, also served as the favicon.
pub const LOGO: Asset = asset!("/assets/logo.svg");

/// Inline data URI so desktop builds (which do not bundle `dx` web assets on disk) always render the logo.
const LOGO_DATA_URI: &str = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCA2NCA2NCIgc2hhcGUtcmVuZGVyaW5nPSJjcmlzcEVkZ2VzIj48cGF0aCBmaWxsPSIjMDBmZjlkIiBkPSJNNDQgMGgxMnY0aC0xMnpNOCA0aDh2NGgtOHpNMzYgNGgxMnY0aC0xMnpNNCA4aDEydjRoLTEyek0zMiA4aDh2NGgtOHpNMjggMTJoNHY0aC00eiIvPjxwYXRoIGZpbGw9IiMwMGM0N2YiIGQ9Ik00OCA0aDh2NGgtOHpNMTYgOGg0djRoLTR6TTQwIDhoMTJ2NGgtMTJ6TTggMTJoMTZ2NGgtMTZ6TTMyIDEyaDEydjRoLTEyeiIvPjxwYXRoIGZpbGw9IiMwMDhmNWYiIGQ9Ik0yNCAxMmg0djRoLTR6TTI4IDE2aDh2NGgtOHoiLz48cGF0aCBmaWxsPSIjZmYyZWU2IiBkPSJNMjAgMTZoOHY0aC04ek0zNiAxNmg4djRoLTh6Ii8+PHBhdGggZmlsbD0iI2ZmMTdmMiIgZD0iTTEyIDIwaDR2NGgtNHpNMjQgMjBoMjR2NGgtMjR6Ii8+PHBhdGggZmlsbD0iI2ZmYTdmYSIgZD0iTTE2IDIwaDh2NGgtOHoiLz48cGF0aCBmaWxsPSIjZDAxMmNkIiBkPSJNNDggMjBoNHY0aC00eiIvPjxwYXRoIGZpbGw9IiNmZjAwZmYiIGQ9Ik04IDI0aDR2NGgtNHpNMjAgMjRoMjh2NGgtMjh6Ii8+PHBhdGggZmlsbD0iI2ZmOWVmZiIgZD0iTTEyIDI0aDh2NGgtOHoiLz48cGF0aCBmaWxsPSIjZDAwMGQ2IiBkPSJNNDggMjRoOHY0aC04eiIvPjxwYXRoIGZpbGw9IiNmNzAwZmYiIGQ9Ik00IDI4aDR2NGgtNHpNMTYgMjhoMzZ2NGgtMzZ6Ii8+PHBhdGggZmlsbD0iI2ZjOWVmZiIgZD0iTTggMjhoOHY0aC04eiIvPjxwYXRoIGZpbGw9IiNjOTAwZDYiIGQ9Ik01MiAyOGg4djRoLTh6Ii8+PHBhdGggZmlsbD0iI2VlMDBmZiIgZD0iTTQgMzJoNHY0aC00ek0xMiAzMmgzNnY0aC0zNnoiLz48cGF0aCBmaWxsPSIjZjk5ZWZmIiBkPSJNOCAzMmg0djRoLTR6Ii8+PHBhdGggZmlsbD0iI2MzMDBkNiIgZD0iTTQ4IDMyaDR2NGgtNHoiLz48cGF0aCBmaWxsPSIjOWIwMGIxIiBkPSJNNTIgMzJoOHY0aC04eiIvPjxwYXRoIGZpbGw9IiNlNjAwZmYiIGQ9Ik04IDM2aDM2djRoLTM2eiIvPjxwYXRoIGZpbGw9IiNiYzAwZDYiIGQ9Ik00NCAzNmg4djRoLTh6Ii8+PHBhdGggZmlsbD0iIzk2MDBiMSIgZD0iTTUyIDM2aDR2NGgtNHoiLz48cGF0aCBmaWxsPSIjYzMxNGZmIiBkPSJNMTIgNDRoMzJ2NGgtMzJ6Ii8+PHBhdGggZmlsbD0iI2ExMTBkNiIgZD0iTTQ0IDQ0aDh2NGgtOHoiLz48cGF0aCBmaWxsPSIjOWYyOGZmIiBkPSJNMjAgNTJoMjB2NGgtMjB6Ii8+PHBhdGggZmlsbD0iIzg1MWZkNiIgZD0iTTQwIDUyaDR2NGgtNHoiLz48cGF0aCBmaWxsPSIjN2MzY2ZmIiBkPSJNMjggNjBoOHY0aC04eiIvPjwvc3ZnPg==";

/// Soulbeet's logo. The art is a 16x16 pixel grid, so keep `size` a multiple
/// of 16: anything else puts its pixels between screen pixels and blurs them.
#[component]
pub fn Logo(size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        img {
            src: LOGO_DATA_URI,
            width: "{size}",
            height: "{size}",
            alt: "Soulbeet",
            class: "{class}",
        }
    }
}
