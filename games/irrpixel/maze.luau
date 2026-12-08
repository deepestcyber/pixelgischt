-- Mazes on a grid of cells, each floor or wall, as a table by
-- `y * width + x` from 0. Cells at odd x and y are rooms; the walls between
-- them are knocked through as a random tree, so there is one way between
-- any two rooms. Width and height are odd, so walls ring the maze.

local maze = {}

maze.FLOOR, maze.WALL = 0, 1

local STEPS = { { 1, 0 }, { -1, 0 }, { 0, 1 }, { 0, -1 } }

-- A maze of `width` × `height` cells, both odd and at least 3.
function maze.generate(width, height)
	local cells = {}
	for i = 0, width * height - 1 do
		cells[i] = maze.WALL
	end
	local x, y = 2 * math.random(0, (width - 3) // 2) + 1, 2 * math.random(0, (height - 3) // 2) + 1
	cells[y * width + x] = maze.FLOOR
	local stack = { { x, y } }
	while #stack > 0 do
		local here = stack[#stack]
		local open = {}
		for _, step in STEPS do
			local nx, ny = here[1] + 2 * step[1], here[2] + 2 * step[2]
			if nx > 0 and nx < width - 1 and ny > 0 and ny < height - 1 and cells[ny * width + nx] == maze.WALL then
				table.insert(open, { nx, ny, step })
			end
		end
		if #open == 0 then
			table.remove(stack)
		else
			local next = open[math.random(#open)]
			local step = next[3]
			cells[(here[2] + step[2]) * width + here[1] + step[1]] = maze.FLOOR
			cells[next[2] * width + next[1]] = maze.FLOOR
			table.insert(stack, { next[1], next[2] })
		end
	end
	return cells
end

-- A wall in the ring that opens on a room: the exit, as `x, y`.
function maze.door(width, height)
	local side = math.random(4)
	local across = 2 * math.random(0, (width - 3) // 2) + 1
	local down = 2 * math.random(0, (height - 3) // 2) + 1
	if side == 1 then
		return across, 0
	elseif side == 2 then
		return across, height - 1
	elseif side == 3 then
		return 0, down
	end
	return width - 1, down
end

-- Steps from `x`, `y` to each floor cell, by `y * width + x`.
function maze.distances(cells, width, height, x, y)
	local seen = { [y * width + x] = 0 }
	local queue, first = { { x, y } }, 1
	while first <= #queue do
		local here = queue[first]
		first += 1
		local d = seen[here[2] * width + here[1]]
		for _, step in STEPS do
			local nx, ny = here[1] + step[1], here[2] + step[2]
			local i = ny * width + nx
			if nx >= 0 and nx < width and ny >= 0 and ny < height and cells[i] == maze.FLOOR and seen[i] == nil then
				seen[i] = d + 1
				table.insert(queue, { nx, ny })
			end
		end
	end
	return seen
end

return maze
