#[derive(Clone, Copy, Default)]
#[repr(C, align(16))]
pub(crate) struct DisplayColorTransform {
    pub(crate) coefficients: [f32; 32],
}

pub(crate) const DISPLAY_COLOR_BUFFER_INDEX: usize = 30;

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;

    use super::DisplayColorTransform;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::NSView;
    use objc2_core_foundation::CFRetained;
    use objc2_core_graphics::{
        CGColorSpace, CGDisplayCopyColorSpace, CGMainDisplayID, kCGColorSpaceSRGB,
    };
    use objc2_quartz_core::CAMetalLayer;

    unsafe extern "C" {
        fn sail_display_color_transform(data: *const u8, length: usize, result: *mut f32) -> bool;
        fn sail_css_neutral_color(coefficients: *const f32, gray: f32, result: *mut f32) -> bool;
        fn sail_display_sample_color(
            coefficients: *const f32,
            source: *const f32,
            samples: *const f32,
            group_alpha: f32,
            background: *const f32,
            overlay: *const f32,
            result: *mut f32,
        ) -> bool;
    }

    fn transform_from_icc(bytes: &[u8]) -> Option<DisplayColorTransform> {
        if !(128..=1024 * 1024).contains(&bytes.len()) {
            return None;
        }
        let mut coefficients = [0.; 32];
        // SAFETY: the profile and fixed-size writable output remain valid for the call.
        unsafe {
            sail_display_color_transform(bytes.as_ptr(), bytes.len(), coefficients.as_mut_ptr())
        }
        .then_some(DisplayColorTransform { coefficients })
    }

    /// Convert resolved display-space vector samples back to the GPUI paint color.
    #[derive(Clone, Copy)]
    pub struct DisplaySampleCompositor(DisplayColorTransform);

    thread_local! {
        static SAMPLE_DISPLAY: RefCell<Option<(gpui::DisplayId, CFRetained<CGColorSpace>, DisplaySampleCompositor)>> = const { RefCell::new(None) };
    }

    impl DisplaySampleCompositor {
        pub fn for_display(display: gpui::DisplayId) -> Option<Self> {
            let id = u32::try_from(u64::from(display)).ok()?;
            let space = CGDisplayCopyColorSpace(id);
            SAMPLE_DISPLAY.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some((prior_id, prior_space, compositor)) = &*cache
                    && *prior_id == display
                    && &**prior_space == &*space
                {
                    return Some(*compositor);
                }
                let profile = CGColorSpace::icc_data(Some(&space))?;
                let compositor = Self(transform_from_icc(&profile.to_vec())?);
                *cache = Some((display, space, compositor));
                Some(compositor)
            })
        }

        pub fn neutral_axis(self, color: gpui::Hsla) -> gpui::Hsla {
            let color: gpui::Rgba = color.into();
            if color.r != color.g || color.g != color.b {
                return color.into();
            }
            let mut channels = [0.; 3];
            // SAFETY: The transform and output arrays are fixed-size and live for the call.
            if unsafe {
                sail_css_neutral_color(self.0.coefficients.as_ptr(), color.r, channels.as_mut_ptr())
            } {
                gpui::Rgba {
                    r: channels[0],
                    g: channels[1],
                    b: channels[2],
                    a: color.a,
                }
                .into()
            } else {
                color.into()
            }
        }

        /// Resolve vector coverage on a transparent layer or over a known opaque base
        /// plus the supplied translucent overlay.
        pub fn resolve(
            self,
            color: gpui::Hsla,
            samples: [f32; 4],
            backdrop: Option<(gpui::Hsla, gpui::Hsla)>,
        ) -> Option<gpui::Hsla> {
            let color: gpui::Rgba = color.into();
            let source = [color.r, color.g, color.b];
            let mut output = [0.; 4];
            let rgba = |value: gpui::Hsla| {
                let value: gpui::Rgba = value.into();
                [value.r, value.g, value.b, value.a]
            };
            let backdrop = backdrop.map(|(base, overlay)| (rgba(base), rgba(overlay)));
            let (base, overlay) = backdrop
                .as_ref()
                .map(|(base, overlay)| (base.as_ptr(), overlay.as_ptr()))
                .unwrap_or((std::ptr::null(), std::ptr::null()));
            // SAFETY: All arrays are fixed-size and live throughout this synchronous call.
            unsafe {
                sail_display_sample_color(
                    self.0.coefficients.as_ptr(),
                    source.as_ptr(),
                    samples.as_ptr(),
                    color.a,
                    base,
                    overlay,
                    output.as_mut_ptr(),
                )
            }
            .then(|| {
                gpui::Rgba {
                    r: output[0],
                    g: output[1],
                    b: output[2],
                    a: output[3],
                }
                .into()
            })
        }
    }

    #[derive(Default)]
    pub(crate) struct DisplayColorManagement {
        profile: Option<CFRetained<CGColorSpace>>,
        transform: DisplayColorTransform,
    }

    impl DisplayColorManagement {
        pub(crate) fn update(&mut self, layer: &CAMetalLayer) -> DisplayColorTransform {
            let space = window_color_space(layer)
                .unwrap_or_else(|| CGDisplayCopyColorSpace(CGMainDisplayID()));
            if self
                .profile
                .as_ref()
                .is_some_and(|prior| &**prior == &*space)
            {
                return self.transform;
            }
            self.transform = DisplayColorTransform::default();
            if let Some(profile) = CGColorSpace::icc_data(Some(&space))
                && profile.len() <= 1024 * 1024
                && let Some(transform) = transform_from_icc(&profile.to_vec())
            {
                self.transform = transform;
                layer.setColorspace(Some(&space));
                self.profile = Some(space);
                return self.transform;
            }
            if let Some(srgb) = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })) {
                layer.setColorspace(Some(&srgb));
            }
            self.profile = Some(space);
            self.transform
        }
    }

    fn window_color_space(layer: &CAMetalLayer) -> Option<CFRetained<CGColorSpace>> {
        let delegate = layer.delegate()?;
        let object: &AnyObject = delegate.as_ref();
        let view = object.downcast_ref::<NSView>()?;
        let screen = view.window()?.screen()?;
        screen.colorSpace()?.CGColorSpace().map(Into::into)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn srgb_compositor() -> DisplaySampleCompositor {
            let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).unwrap();
            let profile = CGColorSpace::icc_data(Some(&space)).unwrap();
            DisplaySampleCompositor(transform_from_icc(&profile.to_vec()).unwrap())
        }

        #[test]
        fn sample_resolution_quantizes_alpha_and_preserves_group_opacity() {
            let compositor = srgb_compositor();
            let color = gpui::rgb(0xa1a1a1).into();
            let resolved = compositor.resolve(color, [0., 0., 1., 1.], None).unwrap();
            assert_eq!(resolved.a, 128. / 255.);
            let group = compositor
                .resolve(color.opacity(0.5), [0., 0., 1., 1.], None)
                .unwrap();
            assert_eq!(group.a, 64. / 255.);
            let backdrop = compositor
                .resolve(
                    color,
                    [0.2; 4],
                    Some((gpui::rgb(0).into(), gpui::rgba(0xf5f5f51f).into())),
                )
                .unwrap();
            assert_eq!(backdrop.a, 1.);
            assert!(compositor.resolve(color, [f32::NAN; 4], None).is_none());
        }

        #[test]
        fn srgb_profile_has_identity_primaries_and_rejects_invalid_profiles() {
            let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).unwrap();
            let profile = CGColorSpace::icc_data(Some(&space)).unwrap();
            let transform = transform_from_icc(&profile.to_vec()).unwrap();
            assert_eq!(transform.coefficients[19], 1.);
            for row in 0..3 {
                for column in 0..3 {
                    let expected = if row == column { 1. } else { 0. };
                    assert!((transform.coefficients[row * 4 + column] - expected).abs() < 0.001);
                    assert!(
                        (transform.coefficients[20 + row * 4 + column] - expected).abs() < 0.001
                    );
                }
            }
            assert!(transform_from_icc(&[]).is_none());
            assert!(transform_from_icc(&[0; 128]).is_none());
            assert_eq!(std::mem::size_of::<DisplayColorTransform>(), 128);
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) use macos::DisplayColorManagement;
#[cfg(target_os = "macos")]
pub use macos::DisplaySampleCompositor;
