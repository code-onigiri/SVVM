local input = ...
local silent = 0
for _, window in ipairs(input.audio.windows) do
    if window.silent then silent = silent + 1 end
end
return {message = "音声解析", analysis = {
    peak = input.audio.peak, rms = input.audio.rms,
    silent_windows = silent, samples = input.audio.samples
}}
