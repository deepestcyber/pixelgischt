-- Irrpixel: one player finds the way out of a maze in the dark. The maze is
-- a map of tiles, new for every game, and is seen only where light falls:
-- around the player, who carries a light, and around the torches the player
-- sets down, which dim and go out. What was seen stays on the display until
-- the fog takes it. The exit is a green door in the outer wall; the time
-- taken runs above the maze.
--
-- Controls: eight arrows, "up", "up_right", "right" and so on round, walk
-- that way while held; "torch" sets a torch down where the player stands.

local rules = require("./rules")
local maze = require("./maze")

-- Frames of the tiles.
local FLOOR, WALL, EXIT = 0, 1, 2
local COLON = 10
-- Layers, bottom up.
local TORCHES, PLAYER, CLOCK = 1, 2, 3

-- The scale of the maze's pictures: the one at which the maze is closest
-- to `rules.rooms` rooms across. Sizes, speeds and light grow with it.
local SCALE = math.clamp(math.round(pg.width / (pg.images.tiles_1.width * (2 * rules.rooms + 1))), 1, 4)
local TILES, BODY, FLAME, DIGITS = "tiles_" .. SCALE, "player_" .. SCALE, "torch_" .. SCALE, "digits_" .. SCALE
local TILE = pg.images[TILES].width
local SIZE = pg.images[BODY].width
local DIGIT = pg.images[DIGITS]
-- Rows of tiles above the maze, for the clock.
local HUD = (DIGIT.height + 2 + TILE - 1) // TILE

local map
-- The arrows, each the way it walks.
local ARROWS = {
	up = { 0, -1 },
	up_right = { 1, -1 },
	right = { 1, 0 },
	down_right = { 1, 1 },
	down = { 0, 1 },
	down_left = { -1, 1 },
	left = { -1, 0 },
	up_left = { -1, -1 },
}

local player = { held = {} }
local torches = {}
local left = rules.torches
local clock = { sprites = {}, shown = "" }
local finished = false
local last = 0

-- Whether a box of `w` × `h` pixels at `x`, `y` lies on floor or exit only.
local function free(x, y, w, h)
	for row = y // TILE, (y + h - 1) // TILE do
		for column = x // TILE, (x + w - 1) // TILE do
			local tile = map:get(column, row)
			if tile ~= FLOOR and tile ~= EXIT then
				return false
			end
		end
	end
	return true
end

-- Whether the player stands on the exit.
local function out()
	for row = player.y // TILE, (player.y + SIZE - 1) // TILE do
		for column = player.x // TILE, (player.x + SIZE - 1) // TILE do
			if map:get(column, row) == EXIT then
				return true
			end
		end
	end
	return false
end

-- `m:ss` for `seconds`.
local function clocked(seconds)
	local s = math.floor(seconds)
	return string.format("%d:%02d", s // 60, s % 60)
end

-- Shows the time on the display and the phone, when it changed.
local function show_time(now)
	local text = string.format("%02d:%02d", math.min(99, now // 60), math.floor(now) % 60)
	if text == clock.shown then
		return
	end
	for i = 1, #text do
		local c = string.sub(text, i, i)
		local frame = if c == ":" then COLON else tonumber(c)
		if string.sub(clock.shown, i, i) ~= c then
			clock.sprites[i]:frame(frame)
		end
	end
	clock.shown = text
	pg.set({ time = clocked(now) })
end

-- Walks the player along one axis by up to `amount` pixels, `sign` the
-- direction; a player walking into a corner by at most `rules.assist`
-- pixels slips round it. `across` says whether the player also walks along
-- the other axis, which then does the slipping itself.
local function walk(axis, sign, amount, across)
	local key = if axis == "x" then "fx" else "fy"
	local target = player[key] + sign * amount
	local x, y = player.x, player.y
	local dx, dy = if axis == "x" then sign else 0, if axis == "y" then sign else 0
	local whole = math.floor(target)
	while (if axis == "x" then x else y) ~= whole and free(x + dx, y + dy, SIZE, SIZE) do
		x, y = x + dx, y + dy
	end
	if (if axis == "x" then x else y) == whole then
		player[key] = target
	else
		player[key] = if axis == "x" then x else y
		if not across then
			-- Blocked: the nearest opening to the side, if close enough.
			for o = 1, rules.assist * SCALE do
				for _, side in { -1, 1 } do
					local sx, sy = if axis == "x" then 0 else side, if axis == "y" then 0 else side
					local clear = true
					for k = 1, o do
						clear = clear and free(x + k * sx, y + k * sy, SIZE, SIZE)
					end
					if clear and free(x + o * sx + dx, y + o * sy + dy, SIZE, SIZE) then
						x, y = x + sx, y + sy
						player.fx, player.fy = x, y
						player.x, player.y = x, y
						return
					end
				end
			end
		end
	end
	player.x, player.y = x, y
end

local function move(dt)
	-- Arrows held together add up.
	local h, v = 0, 0
	for arrow in player.held do
		h += ARROWS[arrow][1]
		v += ARROWS[arrow][2]
	end
	h, v = math.sign(h), math.sign(v)
	if h == 0 and v == 0 then
		return
	end
	local amount = rules.speed * SCALE * dt
	if h ~= 0 and v ~= 0 then
		amount /= math.sqrt(2)
	end
	local x, y = player.x, player.y
	if h ~= 0 then
		walk("x", h, amount, v ~= 0)
	end
	if v ~= 0 then
		walk("y", v, amount, h ~= 0)
	end
	if player.x ~= x or player.y ~= y then
		player.sprite:move(player.x, player.y)
	end
end

local function set_torch(now)
	if left == 0 then
		return
	end
	left -= 1
	pg.set({ torches = left })
	local cx, cy = player.x + SIZE // 2, player.y + SIZE // 2
	local image = pg.images[FLAME]
	local flame = pg.sprite({
		image = FLAME,
		layer = TORCHES,
		dark = true,
		x = cx - image.width // 2,
		y = cy - image.height // 2,
	})
	flame:animate(rules.flicker, "loop")
	flame:expire(rules.torch.life)
	local lantern = pg.lantern({
		x = cx,
		y = cy,
		spread = rules.torch.spread * SCALE,
		strength = rules.torch.strength,
	})
	lantern:expire(rules.torch.life)
	table.insert(torches, { lantern = lantern, lit = now, strength = rules.torch.strength })
end

-- Torches dim as they burn down.
local function dim(now)
	for i = #torches, 1, -1 do
		local torch = torches[i]
		local age = now - torch.lit
		if age >= rules.torch.life then
			table.remove(torches, i)
		elseif age >= (torch.dimmed or 0) + rules.dim_every then
			torch.dimmed = age
			torch.lantern:strength(rules.torch.strength * (1 - age / rules.torch.life))
		end
	end
end

local function start()
	if rules.seed then
		math.randomseed(rules.seed)
	end
	local columns, rows = pg.width // TILE, pg.height // TILE
	-- The maze takes odd sizes; a spare column or row stays wall.
	local width = if columns % 2 == 1 then columns else columns - 1
	local height = rows - HUD
	height = if height % 2 == 1 then height else height - 1
	assert(width >= 3 and height >= 3, "the display is too small for a maze")
	local cells = maze.generate(width, height)
	local dx, dy = maze.door(width, height)

	-- Above the maze nothing; beside and below it, wall.
	local tiles = {}
	for row = 0, rows - 1 do
		for column = 0, columns - 1 do
			local y = row - HUD
			local tile = WALL
			if y < 0 then
				tile = -1
			elseif column < width and y < height then
				tile = if column == dx and y == dy then EXIT else cells[y * width + column]
			end
			table.insert(tiles, tile)
		end
	end
	map = pg.map({ image = TILES, columns = columns, rows = rows, cells = tiles })

	-- The player starts in a room at least half as far from the exit as the
	-- farthest.
	local distances = maze.distances(cells, width, height, dx, dy)
	local far = 0
	for _, d in distances do
		far = math.max(far, d)
	end
	local rooms = {}
	for i, d in distances do
		local x, y = i % width, i // width
		if x % 2 == 1 and y % 2 == 1 and d * 2 >= far then
			table.insert(rooms, { x, y })
		end
	end
	local room = rooms[math.random(#rooms)]
	local inset = (TILE - SIZE) // 2
	player.x, player.y = room[1] * TILE + inset, (room[2] + HUD) * TILE + inset
	player.fx, player.fy = player.x, player.y
	player.sprite = pg.sprite({ image = BODY, layer = PLAYER, dark = true, x = player.x, y = player.y })
	pg.lantern({
		follow = player.sprite,
		x = SIZE / 2,
		y = SIZE / 2,
		spread = rules.glow.spread * SCALE,
		strength = rules.glow.strength,
	})

	local top = (HUD * TILE - DIGIT.height) // 2
	for i = 1, 5 do
		local frame = if i == 3 then COLON else 0
		local x = TILE + (i - 1) * DIGIT.width
		clock.sprites[i] = pg.sprite({ image = DIGITS, frame = frame, layer = CLOCK, x = x, y = top })
	end
	clock.shown = "00:00"
	pg.set({ time = clocked(0), torches = left })
end

local function tick(input)
	local now = pg.time()
	local dt = now - last
	last = now
	if finished then
		return
	end
	for _, event in input do
		if ARROWS[event.control] then
			player.held[event.control] = if event.value ~= 0 then true else nil
		elseif event.control == "torch" and event.value ~= 0 then
			set_torch(now)
		end
	end
	move(dt)
	dim(now)
	show_time(now)
	if out() then
		finished = true
		pg.over("Out in " .. clocked(now))
	end
end

return { start = start, tick = tick }
