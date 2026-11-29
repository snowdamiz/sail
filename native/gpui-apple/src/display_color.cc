#include "../skcms/skcms.h"
#include <cmath>
#include <cstdint>

static bool near_matrix(const skcms_Matrix3x3& a, const skcms_Matrix3x3& b) {
    for (int row = 0; row < 3; ++row) {
        for (int col = 0; col < 3; ++col) {
            if (std::fabs(a.vals[row][col] - b.vals[row][col]) >= 0.001f) return false;
        }
    }
    return true;
}

static bool near_srgb(const skcms_TransferFunction& tf) {
    const auto& srgb = *skcms_sRGB_TransferFunction();
    return std::fabs(tf.g - srgb.g) < 0.001f &&
           std::fabs(tf.a - srgb.a) < 0.001f &&
           std::fabs(tf.b - srgb.b) < 0.001f &&
           std::fabs(tf.c - srgb.c) < 0.001f &&
           std::fabs(tf.d - srgb.d) < 0.001f &&
           std::fabs(tf.e - srgb.e) < 0.001f &&
           std::fabs(tf.f - srgb.f) < 0.001f;
}

extern "C" bool sail_display_color_transform(const uint8_t* data, size_t length, float* result) {
    skcms_ICCProfile profile;
    if (!skcms_Parse(data, length, &profile) || !profile.has_toXYZD50 ||
        profile.data_color_space != skcms_Signature_RGB) return false;

    // Match Chromium's canonicalization of the common SDR display primaries.
    skcms_Matrix3x3 destination = profile.toXYZD50;
    const float d50[] = {0.96420f, 1.f, 0.82491f};
    for (int row = 0; row < 3; ++row) {
        const auto* values = destination.vals[row];
        if (std::fabs(values[0] + values[1] + values[2] - d50[row]) > 0.04f) return false;
    }
    const auto& srgb = skcms_sRGB_profile()->toXYZD50;
    skcms_Matrix3x3 p3;
    if (!skcms_PrimariesToXYZD50(.68f, .32f, .265f, .69f, .15f, .06f,
                                .3127f, .3290f, &p3)) return false;
    skcms_Matrix3x3 texture_destination = destination;
    if (near_matrix(destination, srgb)) {
        destination = texture_destination = srgb;
    } else if (near_matrix(destination, p3)) {
        // Chromium's SkColorSpace uses SkNamedGamut::kDisplayP3 for paint
        // colors, while its compositor derives the texture gamut from primaries.
        destination = {{{0.515102f, 0.291965f, 0.157153f},
                        {0.241182f, 0.692236f, 0.0665819f},
                        {-0.00104941f, 0.0418818f, 0.784378f}}};
        texture_destination = p3;
    }

    skcms_TransferFunction transfer = *skcms_sRGB_TransferFunction();
    if (skcms_MakeUsableAsDestinationWithSingleCurve(&profile) &&
        !near_srgb(profile.trc[0].parametric)) {
        transfer = profile.trc[0].parametric;
    }
    skcms_TransferFunction inverse;
    skcms_Matrix3x3 inverse_matrix;
    if (!skcms_TransferFunction_invert(&transfer, &inverse) ||
        !skcms_Matrix3x3_invert(&destination, &inverse_matrix)) return false;
    if (inverse.g <= 0.f) return false;
    const auto matrix = skcms_Matrix3x3_concat(&inverse_matrix, &srgb);
    for (int row = 0; row < 3; ++row) {
        for (int col = 0; col < 3; ++col) {
            const float value = matrix.vals[row][col];
            if (!std::isfinite(value)) return false;
            result[row * 4 + col] = value;
        }
        result[row * 4 + 3] = 0;
    }
    const float params[] = {inverse.g, inverse.a, inverse.b, inverse.c,
                            inverse.d, inverse.e, inverse.f};
    for (int i = 0; i < 7; ++i) {
        if (!std::isfinite(params[i])) return false;
        result[12 + i] = params[i];
    }
    result[19] = 1.f;
    if (!skcms_Matrix3x3_invert(&texture_destination, &inverse_matrix)) return false;
    const auto texture_matrix = skcms_Matrix3x3_concat(&inverse_matrix, &srgb);
    for (int row = 0; row < 3; ++row) {
        for (int col = 0; col < 3; ++col) {
            const float value = texture_matrix.vals[row][col];
            if (!std::isfinite(value)) return false;
            result[20 + row * 4 + col] = value;
        }
        result[20 + row * 4 + 3] = 0;
    }
    return true;
}
