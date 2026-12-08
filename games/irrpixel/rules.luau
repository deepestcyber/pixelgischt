-- The numbers that make the game. Sizes in pixels, speeds in pixels per
-- second, times in seconds, all at the smallest scale, with tiles of 8
-- pixels; the game scales them with its pictures.
return {
	rooms = 30, -- across the maze, about: the scale of the pictures follows
	speed = 30, -- walking
	assist = 3, -- how far the player slips round a corner when walking into it
	glow = { spread = 20, strength = 3 }, -- the player's own light
	torches = 5, -- for the whole game
	torch = { spread = 16, strength = 3, life = 40 }, -- dims to nothing over its life
	dim_every = 0.5, -- a torch's light changes at most this often
	flicker = 6, -- frames a second of a torch's flame
	seed = nil, -- a number for the same maze every time, for tests
}
