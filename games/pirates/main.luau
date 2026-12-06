-- Pixel Pirates: two sailing ships, players 1 and 2.
--
-- Controls: "rudder" from -1 (to port) to 1 (to starboard), held until changed;
-- "port" and "starboard" fire that side's guns, which then need to reload.
--
-- A ship sails fastest with the wind across, slower before the wind, and
-- hardly at all into it. The arrow in the top left corner shows where the wind
-- blows. Ships leaving the display come back on the other side.

local rules = require("./rules")

local TAU = 2 * math.pi
local SHIP = 24 -- a ship's image is SHIP x SHIP, centred on the ship
local BALL = 4

-- Layers, bottom up.
local SEA, BALLS, SHIPS, FIRE, BARS = 1, 2, 3, 4, 5

local wind = { angle = 0, next = rules.wind_every }
local ships = {}
local balls = {}

-- The angle from a to b, between -pi and pi.
local function towards(a, b)
	return (b - a + math.pi) % TAU - math.pi
end

-- How fast a ship sails, as a share of `rules.speed`, by its heading.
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

-- Plays `image` once, centred on x, y.
local function burst(image, x, y, fps)
	local info = pg.images[image]
	local s = pg.sprite({
		image = image,
		layer = if image == "splash" then SEA else FIRE,
		x = x - info.width // 2,
		y = y - info.height // 2,
		weight = rules.weights[image],
	})
	s:animate(fps, "remove")
end

local function centre(ship)
	local x, y = ship.sprite:position()
	return x + SHIP // 2, y + SHIP // 2
end

-- Sends the ship on from its centre x, y by its heading and the wind.
local function steer(ship, x, y)
	local d = direction(ship.heading)
	local angle = d / rules.directions * TAU
	local v = rules.speed * speed(angle)
	ship.vx, ship.vy = v * math.cos(angle), v * math.sin(angle)
	ship.course = d
	ship.knots = v
	ship.sprite:move(x - SHIP // 2, y - SHIP // 2, ship.vx, ship.vy)
	ship.bar:move(x - 8, y - SHIP // 2 - 3, ship.vx, ship.vy)
end

local function launch(ship)
	ship.heading = ship.start.heading
	ship.rudder = 0
	ship.hp = rules.hp
	ship.ready = { port = 0, starboard = 0 }
	ship.sprite = pg.sprite({ image = ship.image, layer = SHIPS })
	ship.bar = pg.sprite({ image = "bar", layer = BARS, frame = rules.hp })
	ship.sprite:frame(direction(ship.heading))
	steer(ship, ship.start.x, ship.start.y)
	ship.afloat = true
end

local function fire(ship, side, now)
	if not ship.afloat or now < ship.ready[side] then
		return
	end
	ship.ready[side] = now + rules.reload
	local ahead = ship.course / rules.directions * TAU
	local aim = ahead + (if side == "starboard" then math.pi / 2 else -math.pi / 2)
	local x, y = centre(ship)
	local life = rules.range / rules.ball_speed
	for gun = 1, rules.guns do
		local along = (gun - (rules.guns + 1) / 2) * rules.gun_spacing
		local bx = x + along * math.cos(ahead) + 8 * math.cos(aim)
		local by = y + along * math.sin(ahead) + 8 * math.sin(aim)
		local vx = rules.ball_speed * math.cos(aim) + ship.vx
		local vy = rules.ball_speed * math.sin(aim) + ship.vy
		local sprite = pg.sprite({
			image = "ball",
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
			ends = now + life,
			x = bx + vx * life,
			y = by + vy * life,
		})
	end
end

local function sink(ship, now)
	local x, y = centre(ship)
	ship.sprite:remove()
	ship.bar:remove()
	ship.afloat = false
	ship.back = now + rules.respawn
	burst("sink", x, y, 10)
	for _, other in ships do
		if other ~= ship then
			other.score += 1
		end
	end
	print(`{ship.name} sinks; red {ships[1].score}, blue {ships[2].score}`)
end

-- Balls that hit a ship, or fall into the sea at the end of their range.
local function fly(now)
	local flying = {}
	for _, ball in balls do
		local hit = false
		if now >= ball.ends then
			burst("splash", ball.x, ball.y, 12)
			hit = true
		else
			local bx, by = ball.sprite:position()
			bx += BALL // 2
			by += BALL // 2
			for _, ship in ships do
				if ship ~= ball.owner and ship.afloat then
					local x, y = centre(ship)
					if (bx - x) ^ 2 + (by - y) ^ 2 <= rules.hit_radius ^ 2 then
						ball.sprite:remove()
						burst("blast", bx, by, 15)
						ship.hp -= 1
						if ship.hp <= 0 then
							sink(ship, now)
						else
							ship.bar:frame(ship.hp)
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
	-- Off one edge, back on the other.
	local half = SHIP // 2
	local wrapped = false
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
	local d = direction(ship.heading)
	local changed = d ~= ship.course
	if changed then
		ship.sprite:frame(d)
	end
	if changed or wrapped or math.abs(rules.speed * speed(d / rules.directions * TAU) - ship.knots) > 0.5 then
		steer(ship, x, y)
	end
end

local function blow(now)
	if now < wind.next then
		return
	end
	wind.next = now + rules.wind_every
	wind.angle = (wind.angle + (math.random() * 2 - 1) * rules.wind_turn) % TAU
	wind.sprite:frame(math.round(wind.angle / TAU * 16) % 16)
end

local last = 0

local function start()
	wind.sprite = pg.sprite({ image = "wind", layer = BARS, x = 4, y = 4 })
	ships[1] = {
		name = "red",
		image = "ship_red",
		score = 0,
		start = { x = pg.width // 3, y = pg.height // 2, heading = -math.pi / 2 },
	}
	ships[2] = {
		name = "blue",
		image = "ship_blue",
		score = 0,
		start = { x = 2 * pg.width // 3, y = pg.height // 2, heading = math.pi / 2 },
	}
	for _, ship in ships do
		launch(ship)
	end
end

local function tick(input)
	local now = pg.time()
	local dt = now - last
	last = now
	for _, event in input do
		local ship = ships[event.player]
		if ship then
			if event.control == "rudder" then
				ship.rudder = math.clamp(event.value, -1, 1)
			elseif (event.control == "port" or event.control == "starboard") and event.value ~= 0 then
				fire(ship, event.control, now)
			end
		end
	end
	blow(now)
	for _, ship in ships do
		if ship.afloat then
			sail(ship, dt)
		elseif now >= ship.back then
			launch(ship)
		end
	end
	fly(now)
end

return { start = start, tick = tick }
