# Tonic notes

Things measured for the Windows port. They live here, not in upstream's pages,
so that merging upstream does not clash with them.

## Frame rate above 240

On Roblox 2.749.0.1427 (arm64, on Windows) a `DFIntTaskSchedulerTargetFps` of
500 gave 240. A target above 240 does nothing more. Nightcap goes past it by
writing `FramerateCap` in `GlobalBasicSettings_13.xml` and leaving the target
unset.
