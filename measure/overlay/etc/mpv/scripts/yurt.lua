-- Yurt OS: the graphics card decodes the video when it can, which old processors need.
-- What a person writes into ~/.config/mpv/mpv.conf comes first.
local function default(name, value)
  if not mp.get_property_bool("option-info/" .. name .. "/set-locally") and not mp.get_property_bool("option-info/" .. name .. "/set-from-commandline") then mp.set_property(name, value) end
end
mp.command("no-osd apply-profile fast") -- simple scaling, for graphics cards of any age
default("hwdec", "auto-safe")
default("image-display-duration", "inf")
default("save-position-on-quit", "yes")
default("cache-secs", "20")
default("demuxer-max-bytes", "32MiB")
default("demuxer-max-back-bytes", "8MiB")
default("osc", "yes")
default("border", "no") -- the player shows its own buttons
default("autofit-larger", "80%x80%")
