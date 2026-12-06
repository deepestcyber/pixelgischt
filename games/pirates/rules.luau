-- The numbers that make the game. Speeds in pixels per second, times in seconds,
-- angles in radians.
return {
	directions = 32, -- frames of a ship's image
	turn = math.rad(60), -- turn rate at full rudder
	speed = 40, -- with the wind across
	ball_speed = 140,
	range = 220,
	reload = 3,
	guns = 3, -- a side
	gun_spacing = 6, -- along the hull
	hit_radius = 9,
	hp = 10,
	respawn = 4,
	wind_every = 30, -- the wind turns now and then, by up to
	wind_turn = math.rad(60),
	-- The share of the sailors drawing a sprite: ships, their bars and the wind
	-- by all of them, the many short-lived sprites by fewer.
	weights = { ball = 0.25, splash = 0.5, blast = 0.5, sink = 1 },
}
