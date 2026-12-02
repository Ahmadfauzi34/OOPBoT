package io.jeph.oopbot.localmodel.engine

import androidx.annotation.StringRes
import io.jeph.oopbot.R

internal val EngineKind.label: Int
  @StringRes get() = when (this) {
    EngineKind.LLAMA -> R.string.local_models_engine_llama
    EngineKind.LITERT -> R.string.local_models_engine_litert
  }

internal val Backend.label: Int
  @StringRes get() = when (this) {
    Backend.CPU -> R.string.local_models_backend_cpu
    Backend.GPU -> R.string.local_models_backend_gpu
    Backend.NPU -> R.string.local_models_backend_npu
  }
