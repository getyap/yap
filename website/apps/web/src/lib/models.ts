import type { Platform } from "@/lib/release"

export type LocalModel = {
  name: string
  traits: string
  languages: string
  size: string
  recommended?: boolean
}

export type ModelLineup = {
  runtime: string
  models: LocalModel[]
  fallback: string
  note?: string
}

/* Names and sizes match what each app shows: TranscriptionModels.swift on macOS,
   crates/yap-core/src/local_asr.rs on Windows and Linux. */
const ONNX_MODELS: LocalModel[] = [
  {
    name: "Cohere Transcribe 2.0 Nano",
    traits: "Accurate, balanced",
    languages: "14 languages",
    size: "489 MB",
    recommended: true,
  },
  {
    name: "Parakeet Ultra",
    traits: "Fast",
    languages: "25 European languages",
    size: "668 MB",
  },
  {
    name: "Parakeet TDT v3",
    traits: "Fast",
    languages: "25 European languages",
    size: "660 MB",
  },
  {
    name: "Parakeet TDT v2",
    traits: "Fast",
    languages: "English",
    size: "646 MB",
  },
]

const ONNX_FALLBACK =
  "Lost your connection? Yap Cloud can switch to any model you've downloaded. You choose which, or turn it off."

const ONNX_NOTE =
  "Windows and Linux don't have a built-in recognizer like Apple Speech, so dictating offline takes one of these downloads."

export const MODEL_LINEUPS: Record<Platform, ModelLineup> = {
  macos: {
    runtime: "Core ML on the Neural Engine",
    models: [
      {
        name: "Cohere Transcribe 2.0 Nano",
        traits: "Accurate, balanced",
        languages: "14 languages",
        size: "530 MB",
        recommended: true,
      },
      {
        name: "Underdog Bark 3.0",
        traits: "Compact",
        languages: "English",
        size: "435 MB",
      },
      {
        name: "Parakeet Unified",
        traits: "Fastest",
        languages: "English",
        size: "610 MB",
      },
      {
        name: "Parakeet Ultra",
        traits: "Fast",
        languages: "25 European languages",
        size: "632 MB",
      },
      {
        name: "Cohere Transcribe 2.0",
        traits: "Highest accuracy, 16 GB+ RAM",
        languages: "14 languages",
        size: "4.3 GB",
      },
      {
        name: "Apple Speech",
        traits: "Lower accuracy",
        languages: "Built into macOS",
        size: "0 MB",
      },
    ],
    fallback:
      "Lost your connection? Yap Cloud switches to Apple Speech, or to any model you've downloaded.",
  },
  windows: {
    runtime: "INT8 on ONNX Runtime",
    models: ONNX_MODELS,
    fallback: ONNX_FALLBACK,
    note: ONNX_NOTE,
  },
  linux: {
    runtime: "INT8 on ONNX Runtime",
    models: ONNX_MODELS,
    fallback: ONNX_FALLBACK,
    note: ONNX_NOTE,
  },
}
