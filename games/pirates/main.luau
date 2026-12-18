-- Pixel Pirates: up to 8 sailing ships, one for each player, fight as long
-- as anyone sails. Players come and go at any time.
--
-- Controls: "rudder" from -1 (to port) to 1 (to starboard), held until changed;
-- "port" and "starboard" fire that side's guns, which then need to reload.
--
-- A ship sails fastest with the wind across, slower before the wind, and
-- hardly at all into it. The arrow in the top left corner, and on the phones
-- next to the player's ship, shows where the wind blows. As the lobby
-- chose: ships and balls leaving the display come back on the other side,
-- or the edges are walls, which stop ships and where balls fall into the sea.
--
-- A sunk ship's player chooses on the phone: "respawn" sails again,
-- "ashore" gives up the seat, and nothing within `rules.decide` seconds goes
-- ashore too. While someone waits for a seat, a sunk ship goes ashore at
-- once and nobody sails again: its player can wait for a seat like anyone.
-- Kills count for each life: a ship that sinks starts again from none.
--
-- Ships that ram each other both sink. A ship that cannot be hurt, for
-- `rules.protect` seconds after setting sail or by a power-up, sinks what
-- it rams and lets balls pass. Crates with power-ups drift up, as many as
-- the lobby chose, and go after a while; a ship that sails over one takes
-- it: repair, speed, fire power or invulnerable.

local rules = require("./rules")

local TAU = 2 * math.pi

-- Everything on the display at the scale chosen in the lobby: pictures drawn
-- at that scale, sizes, distances and speeds times it.
local SCALE = pg.settings.scale
local SHIP = 24 * SCALE -- a ship's image is SHIP x SHIP, centred on the ship
local BALL = 4 * SCALE
local SPEED = rules.speed * SCALE
local BALL_SPEED = rules.ball_speed * SCALE
local RANGE = rules.range * SCALE
local GUN_SPACING = rules.gun_spacing * SCALE
local HIT_RADIUS = rules.hit_radius * SCALE
local COLLIDE = rules.collide * SCALE
local SHIELD = 32 * SCALE -- the ring round a ship that cannot be hurt
local CRATE = 10 * SCALE
local TAKE = rules.take * SCALE
-- The power-ups, by the frames of the crate's image.
local KINDS = { repair = 0, speed = 1, fire = 2, invulnerable = 3 }
-- How many crates may drift at once, and how often a new one comes, as the
-- lobby chose; none when off.
local POWERUPS = pg.settings.powerups
local CRATES = rules.crates[POWERUPS] or 0
local CRATE_EVERY = rules.crate_every[POWERUPS] or math.huge
-- Whether the edges are walls; else the sea wraps around. Between walls a
-- ship's centre keeps within these, so that its hull and the bar above it
-- stay on the display.
local WALLS = pg.settings.edges == "walls"
local function bounds()
	local half = SHIP // 2
	return half, half + 3 * SCALE, pg.width - half, pg.height - half
end

-- The image `name` at the game's scale; on the phones, at scale 2.
local function image(name)
	return name .. "_" .. SCALE
end
local function phone(name)
	return name .. "_2"
end

-- Layers, bottom up.
local SEA, BALLS, SHIPS, FIRE, BARS = 1, 2, 3, 4, 5

-- The ships' colours, one for each player, as draw.py paints them.
local COLOURS = {
	{ name = "red", hex = "#dc2828" },
	{ name = "blue", hex = "#3264f0" },
	{ name = "green", hex = "#28be3c" },
	{ name = "yellow", hex = "#f0d21e" },
	{ name = "orange", hex = "#f58214" },
	{ name = "purple", hex = "#963cd2" },
	{ name = "cyan", hex = "#1ec8dc" },
	{ name = "pink", hex = "#f56ebe" },
}

local wind = { angle = 0, next = rules.wind_every }
local ships = {} -- by player number
local balls = {}
local crates = {}
local crates_next = 0 -- when the next crate may come
-- The list of ships on the phones: when it may change next, and what it
-- showed last.
local listed = { next = 0, shown = "" }

-- The angle from a to b, between -pi and pi.
local function towards(a, b)
	return (b - a + math.pi) % TAU - math.pi
end

-- How fast a ship sails, as a share of SPEED, by its heading.
local function speed(heading)
	local off = math.abs(towards(wind.angle, heading)) -- 0 is before the wind
	if off <= math.pi / 2 then
		return 0.6 + 0.4 * math.sin(off)
	elseif off <= 0.8 * math.pi then
		return 1 - 0.5 * (off - math.pi / 2) / (0.3 * math.pi)
	end
	return 0.1
end

local function direction(heading)
	return math.round(heading / TAU * rules.directions) % rules.directions
end

-- Plays the image `name` once, centred on x, y.
local function burst(name, x, y, fps)
	local info = pg.images[image(name)]
	local s = pg.sprite({
		image = image(name),
		layer = if name == "splash" then SEA else FIRE,
		x = x - info.width // 2,
		y = y - info.height // 2,
		weight = rules.weights[name],
	})
	s:animate(fps, "remove")
end

local function centre(ship)
	local x, y = ship.sprite:position()
	return x + SHIP // 2, y + SHIP // 2
end

-- How fast `ship` sails heading `angle`, with speed as a power-up.
local function pace(ship, angle)
	local v = SPEED * speed(angle)
	if pg.time() < ship.boosts.speed then
		v *= rules.faster
	end
	return v
end

-- Where the power-ups a ship wears are shown: beside its bar, speed to
-- the left and fire power to the right; their top left corners for the
-- ship's centre x, y.
local function slot(kind, x, y)
	local top = y - SHIP // 2 - 3 * SCALE
	if kind == "speed" then
		return x - 8 * SCALE - CRATE - SCALE, top
	end
	return x + 8 * SCALE + SCALE, top
end

-- Sends the ship on from its centre x, y by its heading and the wind. At a
-- wall, it keeps on only along it.
local function steer(ship, x, y)
	local d = direction(ship.heading)
	local angle = d / rules.directions * TAU
	local v = pace(ship, angle)
	ship.vx, ship.vy = v * math.cos(angle), v * math.sin(angle)
	if WALLS then
		local left, top, right, bottom = bounds()
		x = math.clamp(x, left, right)
		y = math.clamp(y, top, bottom)
		if (x <= left and ship.vx < 0) or (x >= right and ship.vx > 0) then
			ship.vx = 0
		end
		if (y <= top and ship.vy < 0) or (y >= bottom and ship.vy > 0) then
			ship.vy = 0
		end
	end
	ship.course = d
	ship.knots = v
	ship.sprite:move(x - SHIP // 2, y - SHIP // 2, ship.vx, ship.vy)
	ship.bar:move(x - 8 * SCALE, y - SHIP // 2 - 3 * SCALE, ship.vx, ship.vy)
	if ship.shield then
		ship.shield:move(x - SHIELD // 2, y - SHIELD // 2, ship.vx, ship.vy)
	end
	for kind, sprite in ship.worn do
		local ix, iy = slot(kind, x, y)
		sprite:move(ix, iy, ship.vx, ship.vy)
	end
end

-- `ship` wears the power-up `kind` on the display.
local function wear(ship, kind)
	if ship.worn[kind] then
		return
	end
	local x, y = centre(ship)
	local ix, iy = slot(kind, x, y)
	ship.worn[kind] =
		pg.sprite({ image = image("crate"), layer = BARS, frame = KINDS[kind], x = ix, y = iy, vx = ship.vx, vy = ship.vy })
end

-- And no longer, or none when `kind` is nil.
local function unwear(ship, kind)
	for k, sprite in ship.worn do
		if kind == nil or k == kind then
			sprite:remove()
			ship.worn[k] = nil
		end
	end
end

-- Whether `ship` cannot be hurt at `now`.
local function safe(ship, now)
	return now < ship.safe
end

-- `ship` cannot be hurt for `seconds` from `now`, or as long as it could
-- not be already, if that is longer; a blinking ring shows it.
local function protect(ship, now, seconds)
	if seconds <= 0 then
		return
	end
	ship.safe = math.max(ship.safe, now + seconds)
	if not ship.shield then
		local x, y = centre(ship)
		ship.shield = pg.sprite({
			image = image("shield"),
			layer = FIRE,
			x = x - SHIELD // 2,
			y = y - SHIELD // 2,
			vx = ship.vx,
			vy = ship.vy,
		})
		ship.shield:animate(4, "loop")
	end
end

-- The ring goes, with the protection or the ship.
local function unshield(ship)
	if ship.shield then
		ship.shield:remove()
		ship.shield = nil
	end
end

-- The player's own ship on their phone, turned as on the display.
local function show(ship)
	pg.player(ship.player):set({ boat = { image = phone("ship_" .. COLOURS[ship.colour].name), frame = ship.course } })
end

-- Where the ship is, on the tiny map on its player's phone: one of
-- CHART_COLUMNS x CHART_ROWS cells, set when it changes.
local CHART_COLUMNS, CHART_ROWS = 16, 9
local function chart(ship)
	local x, y = centre(ship)
	local column = math.clamp(x * CHART_COLUMNS // pg.width, 0, CHART_COLUMNS - 1)
	local row = math.clamp(y * CHART_ROWS // pg.height, 0, CHART_ROWS - 1)
	local cell = row * CHART_COLUMNS + column
	if cell ~= ship.cell then
		ship.cell = cell
		pg.player(ship.player):set({ chart = { image = "chart", frame = cell } })
	end
end

-- The berth farthest from the ships afloat.
local function berth()
	local best, far = nil, -1
	for _, b in rules.berths do
		local x, y = math.round(b[1] * pg.width), math.round(b[2] * pg.height)
		local near = math.huge
		for _, other in ships do
			if other.afloat then
				local ox, oy = centre(other)
				near = math.min(near, (ox - x) ^ 2 + (oy - y) ^ 2)
			end
		end
		if near > far then
			best, far = { x = x, y = y, heading = math.rad(b[3]) }, near
		end
	end
	return best
end

local function launch(ship)
	local at = berth()
	ship.heading = at.heading
	ship.rudder = 0
	ship.hp = rules.hp
	ship.kills = 0
	ship.ready = { port = 0, starboard = 0 }
	ship.sprite = pg.sprite({ image = image("ship_" .. COLOURS[ship.colour].name), layer = SHIPS })
	ship.bar = pg.sprite({ image = image("bar"), layer = BARS, frame = rules.hp })
	ship.sprite:frame(direction(ship.heading))
	ship.safe = 0
	ship.boosts = { speed = 0, fire = 0 }
	ship.worn = {}
	ship.boosted = nil
	steer(ship, at.x, at.y)
	ship.afloat = true
	protect(ship, pg.time(), rules.protect)
	-- Balls fired before pass it: no sinking where one sets sail.
	ship.since = pg.time()
	ship.decide = nil
	ship.note = nil
	local player = pg.player(ship.player)
	player:layout("wheel")
	player:set({ hull = 1 })
	show(ship)
	ship.cell = nil
	chart(ship)
	listed.next = 0
end

local function fire(ship, side, now)
	if not ship.afloat or now < ship.ready[side] then
		return
	end
	ship.ready[side] = now + rules.reload
	pg.player(ship.player):set({ [side] = { cooldown = rules.reload } })
	local ahead = ship.course / rules.directions * TAU
	local aim = ahead + (if side == "starboard" then math.pi / 2 else -math.pi / 2)
	local x, y = centre(ship)
	local life = RANGE / BALL_SPEED
	for gun = 1, rules.guns do
		local along = (gun - (rules.guns + 1) / 2) * GUN_SPACING
		local bx = x + along * math.cos(ahead) + 8 * SCALE * math.cos(aim)
		local by = y + along * math.sin(ahead) + 8 * SCALE * math.sin(aim)
		local vx = BALL_SPEED * math.cos(aim) + ship.vx
		local vy = BALL_SPEED * math.sin(aim) + ship.vy
		local sprite = pg.sprite({
			image = image("ball"),
			layer = BALLS,
			x = bx - BALL // 2,
			y = by - BALL // 2,
			vx = vx,
			vy = vy,
			weight = rules.weights.ball,
		})
		sprite:expire(life)
		table.insert(balls, {
			sprite = sprite,
			owner = ship,
			fired = now,
			ends = now + life,
			damage = if now < ship.boosts.fire then rules.damage else 1,
			vx = vx,
			vy = vy,
			-- Where it falls into the sea, wrapped onto the display.
			x = if WALLS then bx + vx * life else (bx + vx * life) % pg.width,
			y = if WALLS then by + vy * life else (by + vy * life) % pg.height,
		})
	end
end

-- The player of `ship` gives up the seat; the ship goes with the
-- player's `leave`.
local function ashore(ship)
	ship.decide = nil
	pg.player(ship.player):leave()
end

-- Tells a sunk ship's player how long is left to choose.
local function count(ship, now)
	local left = math.max(0, math.ceil(ship.decide - now))
	local waits = pg.waiting() > 0
	local text = (if ship.by then `Sunk by {ship.by}. ` else "Sunk. ")
		.. (if waits then `Someone waits for your seat: ashore in {left} s.` else `Sail again? {left} s left.`)
	if text ~= ship.note then
		ship.note = text
		pg.player(ship.player):set({ note = text, respawn = { enabled = not waits } })
	end
end

-- `ship` sinks, by a ball of `by` or rammed by `by`; `by` gets a kill if it
-- is still afloat.
local function sink(ship, now, by)
	local x, y = centre(ship)
	ship.sprite:remove()
	ship.bar:remove()
	unshield(ship)
	unwear(ship)
	ship.boosts = { speed = 0, fire = 0 }
	ship.safe = 0
	ship.afloat = false
	burst("sink", x, y, 10)
	ship.kills = 0
	if by and ships[by.player] == by and by.afloat then
		by.kills += 1
	end
	listed.next = 0
	print(`{ship.name} sinks` .. (if by and by.afloat then `, {by.name} has {by.kills}` else ""))
	if pg.waiting() > 0 then
		-- Someone waits for a seat: this one makes room.
		ashore(ship)
		return
	end
	ship.decide = now + rules.decide
	ship.by = if by then by.name else nil
	ship.note = nil
	pg.player(ship.player):layout("sunk")
	count(ship, now)
end

-- The way from a to b across one side of the display, the short way
-- round: what is off one edge comes back on the other. Between walls,
-- the straight way.
local function across(a, b, side)
	if WALLS then
		return b - a
	end
	return (b - a + side / 2) % side - side / 2
end

-- A ball off one edge comes back on the other, as ships do; returns its
-- centre.
local function wrap(ball)
	local bx, by = ball.sprite:position()
	local half = BALL // 2
	bx += half
	by += half
	local x, y = bx, by
	if x < -half then
		x += pg.width + BALL
	elseif x >= pg.width + half then
		x -= pg.width + BALL
	end
	if y < -half then
		y += pg.height + BALL
	elseif y >= pg.height + half then
		y -= pg.height + BALL
	end
	if x ~= bx or y ~= by then
		ball.sprite:move(x - half, y - half, ball.vx, ball.vy)
	end
	return x, y
end

-- Whether a ball is still within the walls; one that reached a wall falls
-- into the sea there.
local function wall(ball)
	local bx, by = ball.sprite:position()
	local x, y = bx + BALL // 2, by + BALL // 2
	if x >= 0 and x < pg.width and y >= 0 and y < pg.height then
		return true
	end
	ball.sprite:remove()
	burst("splash", math.clamp(x, 0, pg.width - 1), math.clamp(y, 0, pg.height - 1), 12)
	return false
end

-- Balls that hit a ship, or fall into the sea at the end of their range.
local function fly(now)
	local flying = {}
	for _, ball in balls do
		local hit = false
		if now >= ball.ends then
			burst("splash", ball.x, ball.y, 12)
			hit = true
		elseif WALLS and not wall(ball) then
			hit = true
		else
			local bx, by = wrap(ball)
			for _, ship in ships do
				if ship ~= ball.owner and ship.afloat and ball.fired >= ship.since and not safe(ship, now) then
					local x, y = centre(ship)
					local dx, dy = across(x, bx, pg.width), across(y, by, pg.height)
					if dx ^ 2 + dy ^ 2 <= HIT_RADIUS ^ 2 then
						ball.sprite:remove()
						burst("blast", bx, by, 15)
						ship.hp -= ball.damage
						if ship.hp <= 0 then
							sink(ship, now, ball.owner)
						else
							ship.bar:frame(ship.hp)
							pg.player(ship.player):set({ hull = ship.hp / rules.hp })
						end
						hit = true
						break
					end
				end
			end
		end
		if not hit then
			table.insert(flying, ball)
		end
	end
	balls = flying
end

local function sail(ship, dt)
	if ship.rudder ~= 0 then
		ship.heading = (ship.heading + ship.rudder * rules.turn * dt) % TAU
	end
	local x, y = centre(ship)
	-- Off one edge, back on the other; or stopped at a wall.
	local half = SHIP // 2
	local wrapped = false
	if WALLS then
		local left, top, right, bottom = bounds()
		wrapped = (x < left and ship.vx < 0)
			or (x > right and ship.vx > 0)
			or (y < top and ship.vy < 0)
			or (y > bottom and ship.vy > 0)
	else
		if x < -half then
			x, wrapped = pg.width + half - 1, true
		elseif x >= pg.width + half then
			x, wrapped = -half, true
		end
		if y < -half then
			y, wrapped = pg.height + half - 1, true
		elseif y >= pg.height + half then
			y, wrapped = -half, true
		end
	end
	local d = direction(ship.heading)
	local changed = d ~= ship.course
	if changed then
		ship.sprite:frame(d)
	end
	if changed or wrapped or math.abs(pace(ship, d / rules.directions * TAU) - ship.knots) > 0.5 then
		steer(ship, x, y)
	end
	if changed then
		show(ship)
	end
	chart(ship)
end

-- Ships that ram each other sink, both, or the one that can be hurt when
-- the other cannot; two that cannot be hurt pass.
-- Ships afloat, by player number.
local function afloat()
	local list = {}
	for _, ship in ships do
		if ship.afloat then
			table.insert(list, ship)
		end
	end
	table.sort(list, function(a, b)
		return a.player < b.player
	end)
	return list
end

local function ram(now)
	local sailing = afloat()
	for i, a in sailing do
		for j = i + 1, #sailing do
			local b = sailing[j]
			if a.afloat and b.afloat then
				local ax, ay = centre(a)
				local bx, by = centre(b)
				local dx, dy = across(ax, bx, pg.width), across(ay, by, pg.height)
				if dx ^ 2 + dy ^ 2 < COLLIDE ^ 2 then
					local sa, sb = safe(a, now), safe(b, now)
					if sa and not sb then
						sink(b, now, a)
					elseif sb and not sa then
						sink(a, now, b)
					elseif not sa and not sb then
						print(`{a.name} and {b.name} ram each other`)
						-- Neither is afloat to get a kill for it.
						a.afloat, b.afloat = false, false
						sink(a, now, b)
						sink(b, now, a)
					end
				end
			end
		end
	end
end

-- `ship` takes a crate's power-up `kind`.
local function take(ship, kind, now)
	print(`{ship.name} takes {kind}`)
	if kind == "repair" then
		ship.hp = math.min(rules.hp, ship.hp + rules.repair)
		ship.bar:frame(ship.hp)
		pg.player(ship.player):set({ hull = ship.hp / rules.hp })
	elseif kind == "invulnerable" then
		protect(ship, now, rules.invulnerable)
	else
		ship.boosts[kind] = now + rules.boost
		wear(ship, kind)
		if kind == "speed" then
			steer(ship, centre(ship))
		end
	end
end

-- Speed and fire power wear off.
local function wane(ship, now)
	for kind, ends in ship.boosts do
		if ends > 0 and now >= ends then
			ship.boosts[kind] = 0
			unwear(ship, kind)
			if kind == "speed" then
				steer(ship, centre(ship))
			end
		end
	end
	if ship.shield and not safe(ship, now) then
		unshield(ship)
	end
end

-- What `ship` has, and for how long, on its player's phone: set when it
-- changes, hidden when there is nothing.
local function boasts(ship, now)
	local parts = {}
	local function add(name, ends)
		if now < ends then
			table.insert(parts, `{name} {math.ceil(ends - now)} s`)
		end
	end
	add("Speed", ship.boosts.speed)
	add("Fire power", ship.boosts.fire)
	add("Invulnerable", ship.safe)
	local text = table.concat(parts, ", ")
	if text ~= ship.boosted then
		ship.boosted = text
		pg.player(ship.player)
			:set({ boosts = if text == "" then { shown = false } else { value = text, shown = true } })
	end
end

-- A new crate now and then, where the ships are not; a ship that comes
-- close takes it, and an old one goes.
local function drift(now)
	if CRATES == 0 then
		return
	end
	local kept = {}
	for _, crate in crates do
		local taken = false
		if now < crate.ends then
			for _, ship in afloat() do
				local x, y = centre(ship)
				local dx, dy = across(x, crate.x, pg.width), across(y, crate.y, pg.height)
				if dx ^ 2 + dy ^ 2 <= TAKE ^ 2 then
					crate.sprite:remove()
					take(ship, crate.kind, now)
					taken = true
					break
				end
			end
			if not taken then
				table.insert(kept, crate)
			end
		end
	end
	crates = kept
	if #crates >= CRATES or now < crates_next then
		return
	end
	crates_next = now + CRATE_EVERY * (0.5 + math.random())
	-- The farthest from the ships of a few places by chance, all within
	-- reach between walls.
	local left, top, right, bottom = bounds()
	if not WALLS then
		left, top, right, bottom = CRATE // 2, CRATE // 2, pg.width - CRATE // 2, pg.height - CRATE // 2
	end
	local best, far = nil, -1
	for _ = 1, 8 do
		local x = math.random(math.min(left, right), math.max(left, right))
		local y = math.random(math.min(top, bottom), math.max(top, bottom))
		local near = math.huge
		for _, ship in afloat() do
			local sx, sy = centre(ship)
			near = math.min(near, across(sx, x, pg.width) ^ 2 + across(sy, y, pg.height) ^ 2)
		end
		if near > far then
			best, far = { x = x, y = y }, near
		end
	end
	local kind = rules.kinds[math.random(#rules.kinds)]
	local sprite = pg.sprite({
		image = image("crate"),
		layer = SEA,
		frame = KINDS[kind],
		x = best.x - CRATE // 2,
		y = best.y - CRATE // 2,
		weight = rules.weights.crate,
	})
	sprite:expire(rules.crate_life)
	table.insert(crates, { sprite = sprite, kind = kind, x = best.x, y = best.y, ends = now + rules.crate_life })
end

-- The wind's arrow on the display and on every phone, in the same 16
-- directions; the phones count degrees clockwise from up.
local function gust()
	local frame = math.round(wind.angle / TAU * 16) % 16
	wind.sprite:frame(frame)
	pg.set({ wind = (frame * 22.5 + 90) % 360 })
end

local function blow(now)
	if now < wind.next then
		return
	end
	wind.next = now + rules.wind_every
	wind.angle = (wind.angle + (math.random() * 2 - 1) * rules.wind_turn) % TAU
	gust()
end

-- The ships on every phone, most kills first: now and then, not every
-- tick.
local function list(now)
	if now < listed.next then
		return
	end
	listed.next = now + rules.list_every
	local order = {}
	for _, ship in ships do
		table.insert(order, ship)
	end
	table.sort(order, function(a, b)
		if a.kills ~= b.kills then
			return a.kills > b.kills
		end
		return a.player < b.player
	end)
	local items, keys = {}, {}
	for _, ship in order do
		local colour = COLOURS[ship.colour]
		local item = {
			image = phone("ship_" .. colour.name),
			-- Sunk ships head north.
			frame = if ship.afloat then ship.course else rules.directions * 3 // 4,
			text = `{ship.name}: {ship.kills}` .. (if ship.afloat then "" else " (sunk)"),
			colour = colour.hex,
		}
		table.insert(items, item)
		table.insert(keys, `{item.image}/{item.frame}/{item.text}`)
	end
	local shown = table.concat(keys, "|")
	if shown ~= listed.shown then
		listed.shown = shown
		pg.set({ ships = items })
	end
end

local last = 0

-- A player comes aboard: a ship of a colour nobody has, by chance. It
-- keeps it when it sails again.
local function join(player)
	local used = {}
	for _, ship in ships do
		used[ship.colour] = true
	end
	local free = {}
	for colour = 1, #COLOURS do
		if not used[colour] then
			table.insert(free, colour)
		end
	end
	-- More players than colours cannot be seated; the last one shares.
	local colour = #COLOURS
	if #free > 0 then
		colour = if rules.first_free then free[1] else free[math.random(#free)]
	end
	local ship = { player = player.number, name = player.name, colour = colour, kills = 0 }
	ships[player.number] = ship
	launch(ship)
end

-- A player is gone, and their ship with them.
local function leave(number)
	local ship = ships[number]
	if not ship then
		return
	end
	if ship.afloat then
		ship.sprite:remove()
		ship.bar:remove()
		unshield(ship)
		unwear(ship)
	end
	ships[number] = nil
	listed.next = 0
end

local function start()
	wind.sprite = pg.sprite({ image = image("wind"), layer = BARS, x = 4 * SCALE, y = 4 * SCALE })
	if rules.seed then
		math.randomseed(rules.seed)
	end
	gust()
	crates_next = pg.time() + CRATE_EVERY / 2
	for _, player in pg.players() do
		join(player)
	end
end

local function tick(input)
	local now = pg.time()
	local dt = now - last
	last = now
	for _, event in input do
		local ship = ships[event.player]
		if not ship then
			continue
		end
		if ship.afloat then
			if event.control == "rudder" then
				ship.rudder = math.clamp(event.value, -1, 1)
			elseif (event.control == "port" or event.control == "starboard") and event.value ~= 0 then
				fire(ship, event.control, now)
			end
		elseif ship.decide and event.value ~= 0 then
			if event.control == "respawn" and pg.waiting() == 0 then
				launch(ship)
			elseif event.control == "ashore" then
				ashore(ship)
			end
		end
	end
	blow(now)
	for _, ship in ships do
		if ship.afloat then
			wane(ship, now)
			sail(ship, dt)
			boasts(ship, now)
		elseif ship.decide then
			if now >= ship.decide then
				ashore(ship)
			else
				count(ship, now)
			end
		end
	end
	ram(now)
	drift(now)
	fly(now)
	list(now)
end

return { start = start, join = join, leave = leave, tick = tick }
