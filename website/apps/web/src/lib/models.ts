import type { Platform } from "@/lib/release"

export type LocalModel = {
  name: string
  traits: string
  languages: string
  size: string
  recommended?: boolean
}

export type ModelLineup = {
  models: LocalModel[]
  /** Who takes over when the internet goes away. */
  backup: string
  fallback: string
  note?: string
}

/* Names and sizes match what each app shows: TranscriptionModels.swift on macOS,
   crates/yap-core/src/local_asr.rs on Windows and Linux. */
const ONNX_MODELS: LocalModel[] = [
  {
    name: "Cohere Transcribe 2.0 Nano",
    traits: "The all-rounder",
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

const ONNX_BACKUP = "Your model"

const ONNX_FALLBACK =
  "Wi-Fi gone? Yap can switch to any model you've downloaded. You pick which."

const ONNX_NOTE =
  "Macs come with a speech recognizer built in. Here, going offline takes one of these downloads first."

export const MODEL_LINEUPS: Record<Platform, ModelLineup> = {
  macos: {
    models: [
      {
        name: "Cohere Transcribe 2.0 Nano",
        traits: "The all-rounder",
        languages: "14 languages",
        size: "530 MB",
        recommended: true,
      },
      {
        name: "Underdog Bark 3.0",
        traits: "The little one",
        languages: "English",
        size: "435 MB",
      },
      {
        name: "Parakeet Unified",
        traits: "The fastest",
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
        traits: "The most accurate, for 16 GB of RAM and up",
        languages: "14 languages",
        size: "4.3 GB",
      },
      {
        name: "Apple Speech",
        traits: "Already on your Mac, less accurate",
        languages: "Varies",
        size: "Built in",
      },
    ],
    backup: "Apple Speech",
    fallback:
      "Wi-Fi gone? Apple Speech steps in, or any model you've downloaded.",
  },
  windows: {
    models: ONNX_MODELS,
    backup: ONNX_BACKUP,
    fallback: ONNX_FALLBACK,
    note: ONNX_NOTE,
  },
  linux: {
    models: ONNX_MODELS,
    backup: ONNX_BACKUP,
    fallback: ONNX_FALLBACK,
    note: ONNX_NOTE,
  },
}
