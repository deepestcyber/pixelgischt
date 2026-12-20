-- The tracer: a test pattern that starts in the middle, crosses the display and bounces off its
-- edges. Any player's "turn" sends it back the way it came.
--
-- As the figurehead, it shows the display's join code too (ADR 45): the QR code that leads a
-- phone to the display, wandering slowly over the display above the pattern. The plain code gets
-- the display's name under it where there is room; a generator's image says what it says itself.

local SPEED = 60 -- pixels per second
local CODE_SPEED = 8 -- pixels per second, slow enough to scan
local CODE_LAYER = 1 -- above the pattern

-- What a display's name may hold, in the order of the frames of `letters`.
local LETTERS = "abcdefghijklmnopqrstuvwxyz0123456789-"
local GAP = 2 -- pixels between the code and its name

local pattern
local vx, vy = SPEED, SPEED / 2

-- The join code and the letters of the name, moving as one: the sprites, each with its offset
-- from the group's top left, the group's size and its velocity.
local code

-- Bounces the group at (x, y) of size (w, h) moving at (vx, vy) off the edges of the display; the
-- new velocity, and whether it changed.
local function bounce(x, y, w, h, vx, vy)
	local right = math.max(0, pg.width - w)
	local bottom = math.max(0, pg.height - h)
	local bounced = false
	if (x <= 0 and vx < 0) or (x >= right and vx > 0) then
		vx = -vx
		bounced = true
	end
	if (y <= 0 and vy < 0) or (y >= bottom and vy > 0) then
		vy = -vy
		bounced = true
	end
	return vx, vy, bounced, right, bottom
end

-- The frames that spell `name`, or nil if it holds something else.
local function spell(name)
	local frames = {}
	for i = 1, #name do
		local at = string.find(LETTERS, string.sub(name, i, i), 1, true)
		if not at then
			return nil
		end
		table.insert(frames, at - 1)
	end
	return frames
end

-- Puts the join code on the display, if the captain gave one and it fits; under the plain code
-- its name, if that fits too.
local function show_code()
	local join = pg.images.join
	if not join or not pg.join or join.width > pg.width or join.height > pg.height then
		return
	end
	local letters = pg.images.letters
	local frames = if pg.join.plain then spell(pg.join.display) else nil
	local label = frames and #frames * letters.width or 0
	local w, h = join.width, join.height
	if frames and #frames > 0 then
		local lw, lh = math.max(w, label), h + GAP + letters.height
		if lw <= pg.width and lh <= pg.height then
			w, h = lw, lh
		else
			frames = nil
		end
	else
		frames = nil
	end
	-- Off the middle, where the pattern starts.
	local x = (pg.width - w) // 4
	local y = (pg.height - h) // 4
	local cvx, cvy = CODE_SPEED, CODE_SPEED * 3 / 4
	code = { sprites = {}, w = w, h = h, vx = cvx, vy = cvy }
	local function place(image, frame, dx, dy)
		local sprite = pg.sprite({
			image = image,
			frame = frame,
			layer = CODE_LAYER,
			x = x + dx,
			y = y + dy,
			vx = cvx,
			vy = cvy,
		})
		table.insert(code.sprites, { sprite = sprite, dx = dx, dy = dy })
	end
	place("join", 0, (w - join.width) // 2, 0)
	if frames then
		local left = (w - label) // 2
		for i, frame in frames do
			place("letters", frame, left + (i - 1) * letters.width, join.height + GAP)
		end
	end
end

local function start()
	local image = pg.images.pattern
	local x = math.max(0, pg.width - image.width) // 2
	local y = math.max(0, pg.height - image.height) // 2
	pattern = pg.sprite({ image = "pattern", x = x, y = y, vx = vx, vy = vy })
	show_code()
end

-- Turns the code round at the edges, all its sprites together.
local function steer_code()
	local first = code.sprites[1]
	local cx, cy = first.sprite:position()
	if not cx then
		return
	end
	local x, y = cx - first.dx, cy - first.dy
	local bounced, right, bottom
	code.vx, code.vy, bounced, right, bottom = bounce(x, y, code.w, code.h, code.vx, code.vy)
	if bounced then
		x, y = math.clamp(x, 0, right), math.clamp(y, 0, bottom)
		for _, part in code.sprites do
			part.sprite:move(x + part.dx, y + part.dy, code.vx, code.vy)
		end
	end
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
	if turn then
		vx, vy = -vx, -vy
	end
	local bounced, right, bottom
	vx, vy, bounced, right, bottom = bounce(x, y, image.width, image.height, vx, vy)
	if bounced or turn then
		pattern:move(math.clamp(x, 0, right), math.clamp(y, 0, bottom), vx, vy)
	end
	if code then
		steer_code()
	end
end

return { start = start, tick = tick }
