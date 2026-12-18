-- The numbers that make the game. Speeds in pixels per second, times in seconds,
-- angles in radians. Sizes, distances and speeds are given at scale 1; the
-- players choose the scale in the lobby (pixelgischt.toml).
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
	-- Two ships whose centres come this close have rammed each other.
	collide = 14,
	-- A ship that sets sail cannot be hurt for this long, shown by a
	-- blinking ring.
	protect = 3,
	hp = 10,
	-- Crates with power-ups, as the lobby chose: at most this many at once,
	-- and a new one about this often, in seconds; each drifts that long.
	crates = { few = 2, many = 5 },
	crate_every = { few = 15, many = 6 },
	crate_life = 25,
	take = 16, -- a ship takes a crate its centre comes this close to
	-- The kinds a crate may hold, each as likely.
	kinds = { "repair", "speed", "fire", "invulnerable" },
	repair = 5, -- hit points back
	boost = 10, -- how long speed and fire power hold
	faster = 1.5, -- speed's share
	damage = 2, -- a ball's hit points with fire power; else 1
	invulnerable = 8,
	-- For tests: a number to seed the chance with, for the same game every
	-- time; and whether a new ship takes the first free colour instead of
	-- one by chance.
	seed = nil,
	first_free = false,
	decide = 10, -- a sunk ship's player has this long to sail again
	list_every = 0.5, -- the phones' list of ships changes at most this often
	-- Where ships set sail: x and y as shares of the display's size, and the
	-- heading in degrees clockwise from east. A new ship takes the place
	-- farthest from the ships afloat.
	berths = {
		{ 1 / 8, 1 / 4, 270 },
		{ 3 / 8, 1 / 4, 270 },
		{ 5 / 8, 1 / 4, 90 },
		{ 7 / 8, 1 / 4, 90 },
		{ 1 / 8, 3 / 4, 270 },
		{ 3 / 8, 3 / 4, 270 },
		{ 5 / 8, 3 / 4, 90 },
		{ 7 / 8, 3 / 4, 90 },
	},
	wind_every = 30, -- the wind turns now and then, by up to
	wind_turn = math.rad(60),
	-- The share of the sailors drawing a sprite: ships, their bars and the wind
	-- by all of them, the many short-lived sprites by fewer.
	weights = { ball = 0.25, splash = 0.5, blast = 0.5, sink = 1, crate = 1 },
}
