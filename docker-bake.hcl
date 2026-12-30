// Builds the three images in one go, so the server and the web app compile once:
//   docker buildx bake -f docker-bake.hcl
// A single image: `docker build --target server .`.

variable "STATIC_RUNTIME_IMAGE" {
  default = "dhi.io/static:20261020-alpine3.23"
}

// A registry reference that keeps the build layers between releases. Empty: no remote cache.
variable "BUILD_CACHE" {
  default = ""
}

group "default" {
  targets = ["server", "frontend", "fullstack"]
}

target "common" {
  platforms = ["linux/amd64"]
  args = {
    STATIC_RUNTIME_IMAGE = STATIC_RUNTIME_IMAGE
  }
  cache-from = BUILD_CACHE == "" ? [] : ["type=registry,ref=${BUILD_CACHE}"]
}

// CI replaces these with the published tags and labels.
target "server-metadata" {
  tags = ["ferrisflow"]
}

target "frontend-metadata" {
  tags = ["ferrisflow-frontend"]
}

target "fullstack-metadata" {
  tags = ["ferrisflow-fullstack"]
}

target "server" {
  inherits = ["common", "server-metadata"]
  target   = "server"
}

target "frontend" {
  inherits = ["common", "frontend-metadata"]
  target   = "frontend"
}

// This image contains both builds, so its layers are the whole cache.
target "fullstack" {
  inherits = ["common", "fullstack-metadata"]
  target   = "fullstack"
  cache-to = BUILD_CACHE == "" ? [] : ["type=registry,ref=${BUILD_CACHE},mode=max"]
}
