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
    bool named_gamut = false;
    if (near_matrix(destination, srgb)) {
        named_gamut = true;
        destination = texture_destination = srgb;
    } else if (near_matrix(destination, p3)) {
        named_gamut = true;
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
    result[3] = named_gamut ? 1.f : 0.f;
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

// Resolve four samples in the encoded display surface before source-over on
// the parent. Return the equivalent unpremultiplied sRGB paint parameters.
extern "C" bool sail_display_sample_color(const float* coefficients,
                                          const float* source,
                                          const float* samples,
                                          float group_alpha,
                                          const float* background,
                                          const float* overlay,
                                          float* result) {
    if (coefficients[19] != 1.f || !std::isfinite(group_alpha) ||
        group_alpha < 0.f || group_alpha > 1.f) return false;
    skcms_Matrix3x3 matrix;
    for (int row = 0; row < 3; ++row) {
        for (int col = 0; col < 3; ++col) matrix.vals[row][col] = coefficients[row * 4 + col];
    }
    const skcms_TransferFunction display = {coefficients[12], coefficients[13],
        coefficients[14], coefficients[15], coefficients[16], coefficients[17], coefficients[18]};
    const auto& srgb = *skcms_sRGB_TransferFunction();
    skcms_Matrix3x3 inverse_matrix;
    skcms_TransferFunction encode_srgb;
    if (!skcms_Matrix3x3_invert(&matrix, &inverse_matrix) ||
        !skcms_TransferFunction_invert(&srgb, &encode_srgb)) return false;
    if (!(display.g > 0.f && display.a > 0.f)) return false;
    float linear[3], encoded[3], backdrop[3] = {};
    auto map_color = [&](const float* rgb, float* output) {
        float in[3];
        for (int c = 0; c < 3; ++c) {
            if (!std::isfinite(rgb[c])) return false;
            in[c] = skcms_TransferFunction_eval(&srgb, rgb[c]);
        }
        for (int c = 0; c < 3; ++c) {
            const auto* row = matrix.vals[c];
            const float mapped = in[0] * row[0] + in[1] * row[1] + in[2] * row[2];
            output[c] = std::fmin(1.f, std::fmax(0.f, skcms_TransferFunction_eval(&display, mapped)));
        }
        return true;
    };
    if (!map_color(source, encoded)) return false;
    if (background) {
        if (!map_color(background, backdrop)) return false;
        for (int c = 0; c < 3; ++c) backdrop[c] = std::round(backdrop[c] * 255.f);
        if (overlay) {
            if (!std::isfinite(overlay[3]) || overlay[3] < 0.f || overlay[3] > 1.f) return false;
            float mapped[3];
            if (!map_color(overlay, mapped)) return false;
            for (int c = 0; c < 3; ++c) {
                backdrop[c] = std::round(mapped[c] * 255.f * overlay[3] + backdrop[c] * (1.f - overlay[3]));
            }
        }
    }
    int alpha_sum = 0, color_sum[3] = {};
    const bool direct_backdrop = background && group_alpha == 1.f;
    for (int i = 0; i < 4; ++i) {
        const float a = samples[i];
        if (!std::isfinite(a) || a < 0.f || a > 1.f) return false;
        alpha_sum += std::lround(a * 255.f);
        for (int c = 0; c < 3; ++c) color_sum[c] += std::lround(encoded[c] * a * 255.f + (direct_backdrop ? backdrop[c] * (1.f - a) : 0.f));
    }
    const int resolved_alpha = (alpha_sum + 2) / 4;
    const int alpha = background ? 255 : std::lround(resolved_alpha * group_alpha);
    result[3] = alpha / 255.f;
    if (alpha == 0) {
        result[0] = result[1] = result[2] = 0.f;
        return true;
    }
    for (int c = 0; c < 3; ++c) {
        const int resolved_color = (color_sum[c] + 2) / 4;
        const float unpremul = (direct_backdrop ? resolved_color
            : std::lround(resolved_color * group_alpha + (background ? backdrop[c] * (1.f - resolved_alpha * group_alpha / 255.f) : 0.f))) / float(alpha);
        const float threshold = display.c * display.d + display.f;
        linear[c] = unpremul <= threshold && display.d > 0.f && display.c > 0.f
            ? (unpremul - display.f) / display.c
            : (std::pow(std::fmax(0.f, unpremul - display.e), 1.f / display.g) - display.b) / display.a;
    }
    for (int c = 0; c < 3; ++c) {
        const auto* row = inverse_matrix.vals[c];
        const float mapped = linear[0] * row[0] + linear[1] * row[1] + linear[2] * row[2];
        result[c] = skcms_TransferFunction_eval(&encode_srgb, mapped);
        if (!std::isfinite(result[c])) return false;
    }
    return true;
}

// Preserve the neutral axis for CSS perceptual colors on canonical sRGB/P3
// displays without changing the legacy sRGB behavior of other paint callers.
extern "C" bool sail_css_neutral_color(const float* coefficients, float gray, float* result) {
    if (coefficients[3] != 1.f || !std::isfinite(gray) || gray < 0.f || gray > 1.f) return false;
    skcms_Matrix3x3 matrix, inverse;
    for (int row = 0; row < 3; ++row) {
        for (int col = 0; col < 3; ++col) matrix.vals[row][col] = coefficients[row * 4 + col];
    }
    if (!skcms_Matrix3x3_invert(&matrix, &inverse)) return false;
    const auto& srgb = *skcms_sRGB_TransferFunction();
    const float target = skcms_TransferFunction_eval(&srgb, gray);
    for (int c = 0; c < 3; ++c) {
        const auto* row = inverse.vals[c];
        const float linear = row[0] * target + row[1] * target + row[2] * target;
        float low = 0.f, high = 1.01f;
        for (int step = 0; step < 25; ++step) {
            const float mid = (low + high) / 2.f;
            if (skcms_TransferFunction_eval(&srgb, mid) < linear) low = mid;
            else high = mid;
        }
        result[c] = (low + high) / 2.f;
    }
    return true;
}
