//! The properties that `Style` knows, as numbers to match on. Their atoms come first on every
//! thread, so `Atom::raw` gives the same number.
#![allow(non_upper_case_globals)]

macro_rules! props {
    ($($id:ident $name:literal,)+) => {
        #[allow(non_camel_case_types)]
        enum N { $($id),+ }
        $(pub const $id: u32 = N::$id as u32;)+
        pub const NAMES: &[&str] = &[$($name),+];
    };
}
props! {
    color "color", display "display", position "position", float "float", clear "clear", top "top", inset_block_start "inset-block-start", right "right", inset_inline_end "inset-inline-end", bottom
    "bottom", inset_block_end "inset-block-end", left "left", inset_inline_start "inset-inline-start", inset "inset", inset_inline "inset-inline", inset_block "inset-block", width "width", inline_size
    "inline-size", height "height", block_size "block-size", min_width "min-width", min_inline_size "min-inline-size", min_height "min-height", min_block_size "min-block-size", max_width "max-width",
    max_inline_size "max-inline-size", max_height "max-height", max_block_size "max-block-size", margin "margin", margin_top "margin-top", margin_block_start "margin-block-start", margin_right
    "margin-right", margin_inline_end "margin-inline-end", margin_bottom "margin-bottom", margin_block_end "margin-block-end", margin_left "margin-left", margin_inline_start "margin-inline-start",
    margin_inline "margin-inline", margin_block "margin-block", padding "padding", padding_top "padding-top", padding_block_start "padding-block-start", padding_right "padding-right", padding_inline_end
    "padding-inline-end", padding_bottom "padding-bottom", padding_block_end "padding-block-end", padding_left "padding-left", padding_inline_start "padding-inline-start", padding_inline "padding-inline",
    padding_block "padding-block", border_width "border-width", border_style "border-style", border_color "border-color", border_top_width "border-top-width", border_block_start_width
    "border-block-start-width", border_right_width "border-right-width", border_inline_end_width "border-inline-end-width", border_bottom_width "border-bottom-width", border_block_end_width
    "border-block-end-width", border_left_width "border-left-width", border_inline_start_width "border-inline-start-width", border_top_style "border-top-style", border_block_start_style
    "border-block-start-style", border_right_style "border-right-style", border_inline_end_style "border-inline-end-style", border_bottom_style "border-bottom-style", border_block_end_style
    "border-block-end-style", border_left_style "border-left-style", border_inline_start_style "border-inline-start-style", border_top_color "border-top-color", border_block_start_color
    "border-block-start-color", border_right_color "border-right-color", border_inline_end_color "border-inline-end-color", border_bottom_color "border-bottom-color", border_block_end_color
    "border-block-end-color", border_left_color "border-left-color", border_inline_start_color "border-inline-start-color", border_inline_width "border-inline-width", border_block_width
    "border-block-width", border_inline_style "border-inline-style", border_block_style "border-block-style", border_inline_color "border-inline-color", border_block_color "border-block-color", border
    "border", border_top "border-top", border_right "border-right", border_bottom "border-bottom", border_left "border-left", border_inline "border-inline", border_block "border-block", border_block_start
    "border-block-start", border_block_end "border-block-end", border_inline_start "border-inline-start", border_inline_end "border-inline-end", border_radius "border-radius", border_top_left_radius
    "border-top-left-radius", border_top_right_radius "border-top-right-radius", border_bottom_right_radius "border-bottom-right-radius", border_bottom_left_radius "border-bottom-left-radius",
    border_start_start_radius "border-start-start-radius", border_start_end_radius "border-start-end-radius", border_end_end_radius "border-end-end-radius", border_end_start_radius
    "border-end-start-radius", box_sizing "box-sizing", overflow "overflow", overflow_x "overflow-x", overflow_inline "overflow-inline", overflow_y "overflow-y", overflow_block "overflow-block", z_index
    "z-index", aspect_ratio "aspect-ratio", vertical_align "vertical-align", flex_direction "flex-direction", flex_wrap "flex-wrap", flex_flow "flex-flow", flex "flex", flex_grow "flex-grow",
    webkit_box_flex "-webkit-box-flex", flex_shrink "flex-shrink", flex_basis "flex-basis", order "order", align_items "align-items", align_self "align-self", align_content "align-content",
    justify_content "justify-content", justify_items "justify-items", justify_self "justify-self", place_items "place-items", place_content "place-content", place_self "place-self", gap "gap", grid_gap
    "grid-gap", row_gap "row-gap", grid_row_gap "grid-row-gap", column_gap "column-gap", grid_column_gap "grid-column-gap", grid_template_columns "grid-template-columns", grid_template_rows
    "grid-template-rows", grid_template "grid-template", grid "grid", grid_template_areas "grid-template-areas", grid_auto_columns "grid-auto-columns", grid_auto_rows "grid-auto-rows", grid_auto_flow
    "grid-auto-flow", grid_column "grid-column", grid_row "grid-row", grid_column_start "grid-column-start", grid_column_end "grid-column-end", grid_row_start "grid-row-start", grid_row_end
    "grid-row-end", grid_area "grid-area", columns "columns", column_count "column-count", column_width "column-width", font_family "font-family", font_size "font-size", font_weight "font-weight",
    font_style "font-style", font "font", font_variant "font-variant", font_variant_ligatures "font-variant-ligatures", font_variant_caps "font-variant-caps", font_variant_numeric "font-variant-numeric",
    font_variant_east_asian "font-variant-east-asian", font_variant_position "font-variant-position", font_feature_settings "font-feature-settings", webkit_font_feature_settings "-webkit-font-feature-settings",
    font_variation_settings "font-variation-settings", font_stretch "font-stretch", font_kerning "font-kerning", font_optical_sizing "font-optical-sizing", webkit_locale "-webkit-locale", line_height "line-height", letter_spacing "letter-spacing", word_spacing "word-spacing", text_align "text-align", text_indent "text-indent", text_transform
    "text-transform", white_space "white-space", white_space_collapse "white-space-collapse", text_wrap "text-wrap", text_wrap_mode "text-wrap-mode", text_wrap_style "text-wrap-style", word_break
    "word-break", unicode_bidi "unicode-bidi", overflow_wrap "overflow-wrap", word_wrap "word-wrap", visibility "visibility", cursor "cursor", list_style_type "list-style-type", list_style_position "list-style-position", list_style
    "list-style", list_style_image "list-style-image", pointer_events "pointer-events", user_select "user-select", webkit_user_select "-webkit-user-select", border_collapse "border-collapse", caption_side "caption-side",
    border_spacing "border-spacing", table_layout "table-layout", direction "direction", text_shadow "text-shadow", tab_size "tab-size", quotes "quotes", fill "fill", stroke "stroke", stroke_width "stroke-width",
    stroke_linecap "stroke-linecap", stroke_linejoin "stroke-linejoin", stroke_miterlimit "stroke-miterlimit", stroke_dasharray "stroke-dasharray", stroke_dashoffset "stroke-dashoffset", fill_opacity
    "fill-opacity", stroke_opacity "stroke-opacity", fill_rule "fill-rule", text_anchor "text-anchor", stop_color "stop-color", stop_opacity "stop-opacity", webkit_text_fill_color
    "-webkit-text-fill-color", accent_color "accent-color", zoom "zoom", text_overflow "text-overflow", webkit_line_clamp "-webkit-line-clamp", webkit_box_orient
    "-webkit-box-orient", content "content", counter_reset "counter-reset", counter_increment "counter-increment", container_type "container-type", container_name "container-name", container "container",
    appearance "appearance", webkit_appearance "-webkit-appearance", object_fit "object-fit", object_position "object-position", scrollbar_width "scrollbar-width", opacity "opacity", background_color
    "background-color", background_image "background-image", background_position "background-position", background_position_x "background-position-x", background_position_y "background-position-y",
    background_size "background-size", background_repeat "background-repeat", background_clip "background-clip", webkit_background_clip "-webkit-background-clip", background_origin "background-origin",
    background_attachment "background-attachment", background "background", mask "mask", webkit_mask "-webkit-mask", mask_image "mask-image", webkit_mask_image "-webkit-mask-image", mask_position
    "mask-position", webkit_mask_position "-webkit-mask-position", mask_size "mask-size", webkit_mask_size "-webkit-mask-size", mask_repeat "mask-repeat", webkit_mask_repeat "-webkit-mask-repeat",
    mask_clip "mask-clip", webkit_mask_clip "-webkit-mask-clip", mask_origin "mask-origin", webkit_mask_origin "-webkit-mask-origin", mask_composite "mask-composite", webkit_mask_composite "-webkit-mask-composite",
    box_shadow "box-shadow", webkit_box_shadow "-webkit-box-shadow", outline "outline", outline_width "outline-width", outline_style "outline-style", outline_color "outline-color", outline_offset
    "outline-offset", transform "transform", webkit_transform "-webkit-transform", translate "translate", rotate "rotate", scale "scale", transform_origin "transform-origin", webkit_transform_origin
    "-webkit-transform-origin", filter "filter", webkit_filter "-webkit-filter", backdrop_filter "backdrop-filter", clip_path "clip-path", webkit_clip_path "-webkit-clip-path", clip "clip", mix_blend_mode
    "mix-blend-mode", isolation "isolation", text_decoration "text-decoration", text_decoration_line "text-decoration-line", text_decoration_color "text-decoration-color", text_decoration_style
    "text-decoration-style", text_decoration_thickness "text-decoration-thickness", text_underline_offset "text-underline-offset", will_change "will-change", webkit_text_stroke "-webkit-text-stroke", webkit_text_stroke_width "-webkit-text-stroke-width", webkit_text_stroke_color "-webkit-text-stroke-color", paint_order "paint-order", backface_visibility "backface-visibility", webkit_backface_visibility "-webkit-backface-visibility", transform_style "transform-style", webkit_transform_style
    "-webkit-transform-style", webkit_app_region "-webkit-app-region", contain "contain", content_visibility "content-visibility", contain_intrinsic_size "contain-intrinsic-size", contain_intrinsic_width "contain-intrinsic-width",
    contain_intrinsic_height "contain-intrinsic-height", contain_intrinsic_inline_size "contain-intrinsic-inline-size", contain_intrinsic_block_size "contain-intrinsic-block-size", perspective "perspective", webkit_perspective "-webkit-perspective",
    transition "transition", webkit_transition "-webkit-transition", animation "animation", webkit_animation "-webkit-animation", transition_property "transition-property", transition_duration
    "transition-duration", transition_delay "transition-delay", transition_timing_function "transition-timing-function", animation_name "animation-name", animation_duration "animation-duration",
    animation_delay "animation-delay", animation_timing_function "animation-timing-function", animation_iteration_count "animation-iteration-count", animation_direction "animation-direction",
    animation_fill_mode "animation-fill-mode", animation_play_state "animation-play-state", color_scheme "color-scheme", all "all",
    clip_rule "clip-rule", dominant_baseline "dominant-baseline", alignment_baseline "alignment-baseline", image_rendering "image-rendering", vector_effect "vector-effect", transform_box "transform-box",
    anchor_name "anchor-name", anchor_scope "anchor-scope", position_anchor "position-anchor", position_area "position-area", position_try_fallbacks "position-try-fallbacks", position_try_order "position-try-order",
    position_visibility "position-visibility",
}
