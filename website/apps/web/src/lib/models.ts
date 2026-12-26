import type { Platform } from "@/lib/release"

export type Lab = "cohere" | "nvidia" | "apple" | "underdog"

export type LocalModel = {
  name: string
  lab: Lab
  traits: string
  languages: string
  size: string
  recommended?: boolean
}

export type ModelLineup = {
  models: LocalModel[]
  /** Who takes over when the internet goes away, until you pick someone else. */
  backup: string
  note?: string
}

/* Names and sizes match what each app shows: TranscriptionModels.swift on macOS,
   crates/yap-core/src/local_asr.rs on Windows and Linux. */
const ONNX_MODELS: LocalModel[] = [
  {
    name: "Parakeet Ultra",
    lab: "nvidia",
    traits: "Fast and reliable",
    languages: "25 European languages",
    size: "668 MB",
    recommended: true,
  },
  {
    name: "Cohere Transcribe 2.0 Nano",
    lab: "cohere",
    traits: "Best for longer clips",
    languages: "14 languages",
    size: "489 MB",
  },
  {
    name: "Parakeet TDT v3",
    lab: "nvidia",
    traits: "Fast",
    languages: "25 European languages",
    size: "660 MB",
  },
  {
    name: "Parakeet TDT v2",
    lab: "nvidia",
    traits: "Fast",
    languages: "English",
    size: "646 MB",
  },
]

const ONNX_NOTE =
  "Macs come with a speech recognizer built in. Here, going offline takes one of these downloads first."

export const MODEL_LINEUPS: Record<Platform, ModelLineup> = {
  macos: {
    models: [
      {
        name: "Underdog Bark 3.0",
        lab: "underdog",
        traits: "Compact, high English accuracy",
        languages: "English",
        size: "435 MB",
        recommended: true,
      },
      {
        name: "Parakeet Unified",
        lab: "nvidia",
        traits: "The fastest",
        languages: "English",
        size: "610 MB",
      },
      {
        name: "Parakeet Ultra",
        lab: "nvidia",
        traits: "Fast",
        languages: "25 European languages",
        size: "632 MB",
      },
      {
        name: "Cohere Transcribe 2.0 Nano",
        lab: "cohere",
        traits: "Best for longer clips",
        languages: "14 languages",
        size: "454 MB",
      },
      {
        name: "Cohere Transcribe 2.0",
        lab: "cohere",
        traits: "The most accurate, for 16 GB of RAM and up",
        languages: "14 languages",
        size: "4.3 GB",
      },
      {
        name: "Apple Speech",
        lab: "apple",
        traits: "Already on your Mac, less accurate",
        languages: "Varies",
        size: "Built in",
      },
    ],
    backup: "Apple Speech",
  },
  windows: {
    models: ONNX_MODELS,
    backup: ONNX_MODELS[0].name,
    note: ONNX_NOTE,
  },
  linux: {
    models: ONNX_MODELS,
    backup: ONNX_MODELS[0].name,
    note: ONNX_NOTE,
  },
}
