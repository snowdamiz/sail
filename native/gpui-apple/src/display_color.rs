#[derive(Clone, Copy, Default)]
#[repr(C, align(16))]
pub(crate) struct DisplayColorTransform {
    pub(crate) coefficients: [f32; 32],
}

pub(crate) const DISPLAY_COLOR_BUFFER_INDEX: usize = 30;

#[cfg(target_os = "macos")]
mod macos {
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
