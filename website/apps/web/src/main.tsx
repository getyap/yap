import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import { createBrowserRouter, Navigate, RouterProvider } from "react-router"

import "@workspace/ui/globals.css"
import "@/styles.css"
import { HomePage } from "@/pages/home"

const router = createBrowserRouter([
  { index: true, element: <HomePage /> },
  { path: "*", element: <Navigate to="/" replace /> },
])

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <RouterProvider router={router} />
  </StrictMode>
)
