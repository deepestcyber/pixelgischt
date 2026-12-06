-- The tracer: a test pattern that starts in the middle, crosses the display and bounces off its
-- edges. Any player's "turn" sends it back the way it came.

local SPEED = 60 -- pixels per second

local pattern
local vx, vy = SPEED, SPEED / 2

local function start()
	local image = pg.images.pattern
	local x = math.max(0, pg.width - image.width) // 2
	local y = math.max(0, pg.height - image.height) // 2
	pattern = pg.sprite({ image = "pattern", x = x, y = y, vx = vx, vy = vy })
end

local function tick(input)
	local turn = false
	for _, event in input do
		if event.control == "turn" and event.value ~= 0 then
			turn = not turn
		end
	end
	local x, y = pattern:position()
	local image = pg.images.pattern
	local right = math.max(0, pg.width - image.width)
	local bottom = math.max(0, pg.height - image.height)
	local bounced = turn
	if turn then
		vx, vy = -vx, -vy
	end
	if (x <= 0 and vx < 0) or (x >= right and vx > 0) then
		vx = -vx
		bounced = true
	end
	if (y <= 0 and vy < 0) or (y >= bottom and vy > 0) then
		vy = -vy
		bounced = true
	end
	if bounced then
		pattern:move(math.clamp(x, 0, right), math.clamp(y, 0, bottom), vx, vy)
	end
end

return { start = start, tick = tick }
