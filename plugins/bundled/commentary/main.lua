local input = ...
local stats, names, total = {}, {}, 0
local changes, frames = {}, {}
local function mark(frame, delta)
    if not changes[frame] then frames[#frames + 1] = frame end
    changes[frame] = (changes[frame] or 0) + delta
end
for _, clip in ipairs(input.timeline.voices) do
    local name = clip.character
    if not stats[name] then
        names[#names + 1] = name
        stats[name] = {frames = 0, lines = 0}
    end
    local s = stats[name]
    s.frames, s.lines = s.frames + clip.duration_frames, s.lines + 1
    total = total + clip.duration_frames
    mark(clip.start_frame, 1)
    mark(clip.start_frame + clip.duration_frames, -1)
end
if total == 0 then return {message = '対象のボイスがありません。未選択でシーン全体を集計できます。'} end
table.sort(names)
table.sort(frames)
local active, previous, gaps, overlap = 0, frames[1], 0, 0
local gap_start, longest_gap = nil, 0
local overlap_start, longest_overlap, since = nil, 0, nil
for _, frame in ipairs(frames) do
    local length = frame - previous
    if active == 0 then
        gaps = gaps + length
        if length > longest_gap then gap_start, longest_gap = previous, length end
    elseif active >= 2 then
        overlap = overlap + length
    end
    active, previous = active + changes[frame], frame
    if active >= 2 then
        since = since or frame
    elseif since then
        if frame - since > longest_overlap then overlap_start, longest_overlap = since, frame - since end
        since = nil
    end
end
local seconds = input.timeline.frame_rate_den / input.timeline.frame_rate_num
local rows = {
    string.format('最初から最後のセリフまで %.2f秒　空白 %.2f秒　重なり %.2f秒',
        (previous - frames[1]) * seconds, gaps * seconds, overlap * seconds)
}
local peaks, targets = {}, {}
local function peak(name, start, length)
    if not start then return end
    peaks[#peaks + 1] = string.format('最長の%s %dfから %.2f秒', name, start, length * seconds)
    targets[#targets + 1] = {label = name .. 'へ移動', frame = start}
end
peak('空白', gap_start, longest_gap)
peak('重なり', overlap_start, longest_overlap)
if #peaks > 0 then rows[#rows + 1] = table.concat(peaks, '　') end
rows[#rows + 1] = '発話時間（クリップ尺・重複を含む）'
for _, name in ipairs(names) do
    local s = stats[name]
    rows[#rows + 1] = string.format('%s　%d行　%.2f秒　%.1f%%', name, s.lines,
        s.frames * seconds, 100 * s.frames / total)
end
return {message = table.concat(rows, '\n'), targets = #targets > 0 and targets or nil}
