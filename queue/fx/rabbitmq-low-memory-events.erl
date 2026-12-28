%% What happens in the broker while the worker goes through a dead-letter queue: it gets low on
%% memory, it stands still for a while, and other clients use the same queues.
V = <<"/">>,
{ok, C} = amqp_connection:start({amqp_params_direct, none, none, V, node(), none, []}),
{ok, Ch} = amqp_connection:open_channel(C),
%% Of a topic, or of a group of it, and of a queue for functions.
Dlq = fun(<<"fx.", _/binary>> = Topic) -> <<"iii.", Topic/binary, ".dlq">>;
         (Name) -> <<"iii.__fn_queue::", Name/binary, "::dlq.queue">> end,
Publish = fun(Key, Id, Body) ->
    Properties = {'P_basic', <<"application/json">>, undefined, [], 2, undefined, undefined, undefined, undefined,
                  Id, undefined, undefined, undefined, undefined, undefined},
    amqp_channel:cast(Ch, {'basic.publish', 0, <<>>, Key, false, false}, {amqp_msg, Properties, Body})
end,
Delete = fun(Name) -> amqp_channel:call(Ch, {'queue.delete', 0, Dlq(Name), false, false, false}) end,
%% A JSON text of so many bytes.
Text = fun(Bytes) -> <<$", (binary:copy(<<"x">>, Bytes - 2))/binary, $">> end,
Queue = fun(Name) -> {ok, Q} = rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, Dlq(Name))), Q end,
Pid = fun(Name) -> case amqqueue:get_pid(Queue(Name)) of {Local, _} -> whereis(Local); P -> P end end,
Letter = fun(Topic, N) ->
    <<"{\"job\":{\"id\":\"fx-", (integer_to_binary(N))/binary, "\",\"topic\":\"", Topic/binary, "\",\"data\":{},\"attempts_made\":1,",
      "\"max_attempts\":1,\"created_at\":1750000000000},\"error\":\"the subscriber said no\",\"exhausted_at\":1750000001000}">>
end,
%% How many messages somebody has and did not settle.
Out = fun(Name) ->
    Q = Queue(Name),
    case amqqueue:get_type(Q) of
        rabbit_quorum_queue -> {ok, {_, N}, _} = ra:leader_query(amqqueue:get_pid(Q), {rabbit_fifo, query_messages_checked_out, []}), N;
        _ -> [{_, N}] = rabbit_amqqueue:info(Q, [messages_unacknowledged]), N
    end
end,
Until = fun(Is) -> (fun Again() -> case Is() of true -> ok; _ -> timer:sleep(1), Again() end end)() end,
%% How often a client asked how many messages a queue has.
AskedAll = fun(Name) -> case ets:whereis(fx_asked) of undefined -> 0; _ -> ets:lookup_element(fx_asked, Name, 2, 0) end end,
Asked = fun(Name) -> AskedAll(Dlq(Name)) end,
When = fun(Name, Do) -> spawn(fun() -> Until(fun() -> Out(Name) > 0 end), Do() end) end,
After = fun(Name, Do) -> When(Name, fun() -> Until(fun() -> Out(Name) =:= 0 end), Do() end) end,
Defined = fun(Name, Do) -> spawn(fun() ->
    Until(fun() -> case rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, <<"iii.__fn_queue::", Name/binary, ".queue">>)) of
        {ok, Q} -> rabbit_amqqueue:info(Q, [consumers]) =:= [{consumers, 1}]; _ -> false end end), Do()
end) end,
%% Another publisher has a job that calls this function.
Does = fun(Function, Input) ->
    Job = {'P_basic', <<"application/json">>, undefined, [{<<"function_id">>, longstr, Function}], 2, undefined, undefined,
           undefined, undefined, <<"fx-look">>, undefined, undefined, undefined, undefined, undefined},
    amqp_channel:cast(Ch, {'basic.publish', 0, <<>>, <<"iii.__fn_queue::fxjobs.queue">>, false, false}, {amqp_msg, Job, Input})
end,
Look = fun(Topic) -> Does(<<"queue::dead">>, <<"{\"topic\":\"", Topic/binary, "\"}">>) end,
%% `rabbitmqctl set_vm_memory_high_watermark`: no publisher is read until it is over. That is after so many
%% milliseconds, and not before `Over`. If that does not come in 30 seconds it is over too, for the later cases.
Watermark = fun(Memory) -> vm_memory_monitor:set_vm_memory_high_watermark(Memory) end,
Low = fun(Ms, Over) ->
    P = Pid(<<"fxwait">>), sys:suspend(P), timer:sleep(Ms),
    {_, Ref} = spawn_monitor(Over), receive {'DOWN', Ref, _, _, _} -> ok after 30000 -> ok end, timer:sleep(200),
    Watermark(0.6), timer:sleep(200), sys:resume(P)
end,
%% A client asked for the messages of a queue so many times more.
More = fun(Name, Times) -> fun() -> Before = Asked(Name), Until(fun() -> Asked(Name) >= Before + Times end) end end,
Connection = fun(Channel) -> [{_, Infos}] = ets:lookup(channel_created, Channel), proplists:get_value(connection, Infos) end,
%% Low on memory as a look at these queues begins. Then the worker asked all that it asks before.
Begins = fun(Name, Do) -> {Dlq(Name), spawn(fun() -> receive {low, Channel} -> Do(Channel) end end)} end,
%% The worker waits 5 seconds for the answer on what it writes, and asks for the messages of the queue behind that.
Late = fun(Name) -> Begins(Name, fun(_) -> Low(4000, More(Name, 1)) end) end,
Lows = maps:from_list([
    Begins(<<"fxtail">>, fun(_) -> Low(9000, fun() -> ok end) end),
    %% Until the look at a queue of a later case, which writes nothing.
    Begins(<<"fxlow">>, fun(_) -> Low(0, More(<<"fxheld">>, 1)) end),
    %% Until the end of the look in the next case, which finds that the broker takes no messages.
    Begins(<<"fxlate">>, fun(_) -> Low(4000, More(<<"fxlimit">>, 3)) end),
    Late(<<"fxlate2">>), Late(<<"fxlate3">>),
    %% Here it writes the others again before it asks: that waits too, on the connection of the look.
    Begins(<<"fxlate4">>, fun(Channel) ->
        Low(0, fun() -> Until(fun() -> rabbit_reader:info(Connection(Channel), [state]) =:= [{state, blocked}] end) end)
    end),
    Begins(<<"fxlate5">>, fun(_) ->
        amqp_channel:call(Ch, {'exchange.delete', 0, <<"iii.__fn_queue::fxlate5::dlq">>, false, false}), Low(4000, More(<<"fxlate5">>, 1))
    end)
]),

%% Large messages, and later a limit for one of the queues.
[Publish(Dlq(Name), <<"fx-late">>, Text(1048576)) || Name <- [<<"fxlate">>, <<"fxlate2">>, <<"fxlate3">>, <<"fxlate4">>, <<"fxlate5">>]],
[Publish(Dlq(<<"fxlate4">>), <<"fx-next">>, <<"4">>) || _ <- lists:seq(1, 40)],
[Publish(Dlq(<<"fxlong">>), <<"fx-long">>, <<"1">>) || _ <- lists:seq(1, 3000)],
[Publish(Dlq(Name), <<"fx-one">>, <<"1">>) || Name <- [<<"fxstop">>, <<"fx.cut.@b">>], _ <- lists:seq(1, 1000)],
[Publish(Dlq(Name), <<"fx-", (integer_to_binary(N))/binary>>, <<"1">>) || Name <- [<<"fxheld">>, <<"fxpage">>, <<"fxbusy">>], N <- lists:seq(1, 3)],
Publish(Dlq(<<"fx.cut.@a">>), <<"fx-1">>, Letter(<<"fx.cut">>, 1)),
[Publish(Dlq(<<"fx.halt">>), <<"fx-n">>, Letter(<<"fx.halt">>, N)) || N <- lists:seq(1, 40)],
Publish(Dlq(<<"fxbig">>), <<"fx-big">>, Text(12582912)),
%% A look asks for 16 at first, then for 200 small ones, and for about 4 MB once it knows a size. Each time
%% a few small ones come first, so that no look waits for a large one. Then one comes that is too large for
%% the ones behind it.
Grows = fun(Name) ->
    Small = fun(N) -> [Publish(Dlq(Name), <<"fx-small">>, <<"1">>) || _ <- lists:seq(1, N)] end,
    Small(19), [begin Publish(Dlq(Name), <<"fx-large">>, Text(Bytes)), Small(N) end || {Bytes, N} <- [{65536, 199}, {204800, 63}, {716800, 20}]],
    Until(fun() -> rabbit_amqqueue:info(Queue(Name), [messages_ready]) =:= [{messages_ready, 304}] end)
end,
Grows(<<"fxlarge">>), Grows(<<"fxlarge2">>),
rabbit_policy:set(V, <<"fx-little">>, <<"^iii\\.__fn_queue::fxlate4::dlq\\.queue$">>,
                  [{<<"max-length">>, 1}, {<<"overflow">>, <<"reject-publish">>}], 1, <<"queues">>, <<"guest">>),

%% How often each queue was asked. Two queues are deleted when they are asked while the worker has
%% messages of them: that is the end of its look, and not yet the end of the call. Two more stand
%% still at that moment, one of them when it is asked again.
Ends = #{Dlq(<<"fxgone">>) => <<"fxgone">>, Dlq(<<"fxgone2">>) => <<"fxgone2">>, Dlq(<<"fxheld">>) => <<"fxheld">>, Dlq(<<"fxpage">>) => <<"fxpage">>},

%% The network loses each connection that asks how many messages `fxdrop` has, when the worker opened
%% one more channel on it and declares the queue there. The queue answers only when the reader of
%% the connection stands still. The reader then has to stop behind the `channel.open`, so it never
%% reads the declare. The connection ends without a reset.
Drop = Dlq(<<"fxdrop">>),
Has = fun(P, Kind) -> Until(fun() -> {_, All} = process_info(P, messages), lists:keymember(Kind, 1, All) end) end,
Lose = fun(Channel) ->
    Self = self(), Reader = Connection(Channel),
    [Socket] = [Link || Link <- element(2, process_info(Reader, links)), is_port(Link)],
    %% Not between a packet and the ask for the next one: no more would come.
    Until(fun() ->
        erlang:suspend_process(Reader), inet:getopts(Socket, [active]) =:= {ok, [{active, once}]}
            orelse begin erlang:resume_process(Reader), false end
    end),
    sys:resume(Pid(<<"fxdrop">>)), Has(Reader, tcp),
    spawn(fun() -> sys:suspend(Reader, infinity), Self ! stopped end), Has(Reader, system),
    erlang:resume_process(Reader), receive stopped -> ok end, Has(Reader, tcp),
    inet:setopts(Socket, [{linger, {false, 0}}]), sys:suspend(Pid(<<"fxdrop">>)), exit(Reader, kill)
end,
sys:suspend(Pid(<<"fxdrop">>)),

spawn(fun() ->
    process_flag(priority, high),
    ets:new(fx_asked, [named_table, public]),
    erlang:trace_pattern({rabbit_amqqueue, stat, 1}, [{'_', [], [{return_trace}]}], []),
    erlang:trace_pattern({rabbit_queue_type, consume, 3}, true, []),
    erlang:trace(all, true, [call]),
    %% The channel stands still while it does its part, so the worker does nothing before that.
    Meanwhile = fun(Channel, Do) -> erlang:suspend_process(Channel), Do(), erlang:resume_process(Channel) end,
    (fun Again(Asks, Rest) -> receive
        {trace, Channel, call, {_, consume, [Q | _]}} ->
            {resource, _, _, Name} = amqqueue:get_name(Q),
            case Rest of
                #{Name := P} -> Meanwhile(Channel, fun() -> Watermark({absolute, 1000}), Until(fun() -> rabbit_alarm:get_alarms() =/= [] end) end), P ! {low, Channel};
                _ -> ok
            end,
            Again(Asks, maps:remove(Name, Rest));
        {trace, Channel, call, {_, stat, [Q]}} ->
            {resource, _, _, Name} = amqqueue:get_name(Q), Name =:= Drop andalso spawn(fun() -> Lose(Channel) end),
            Again(Asks#{Channel => Q}, Rest);
        {trace, Channel, return_from, _, _} ->
            #{Channel := Q} = Asks, {resource, _, _, Name} = amqqueue:get_name(Q),
            ets:update_counter(fx_asked, Name, 1, {Name, 0}),
            case Ends of
                #{Name := <<"fxpage">>} -> Out(<<"fxpage">>) > 0 andalso sys:suspend(Pid(<<"fxpage">>));
                #{Name := <<"fxheld">>} ->
                    Out(<<"fxheld">>) > 0 andalso ets:update_counter(fx_asked, held, 1, {held, 0}) =:= 2 andalso sys:suspend(Pid(<<"fxheld">>));
                #{Name := Short} -> Meanwhile(Channel, fun() -> Out(Short) > 0 andalso rabbit_amqqueue:delete(Q, false, false, <<"guest">>) end);
                _ -> ok
            end,
            Again(maps:remove(Channel, Asks), Rest);
        _ -> Again(Asks, Rest)
    end end)(#{}, Lows)
end),

%% Three queues stand still, and each has somebody who looks at it. Two of them were counted before.
Defined(<<"fxfrozen">>, fun() -> sys:suspend(Pid(<<"fxfrozen">>)) end),
spawn(fun() ->
    Until(fun() -> Asked(<<"fxfirst">>) > 0 end), Look(<<"__fn_queue::fxfrozen">>)
end),
Defined(<<"fxlate">>, fun() ->
    Slow = [<<"iii.fx.slow.@a.dlq">>, <<"iii.fx.slow.@b.dlq">>], Before = [AskedAll(Name) || Name <- Slow],
    Until(fun() -> lists:all(fun({Name, N}) -> AskedAll(Name) > N end, lists:zip(Slow, Before)) end),
    [begin {ok, Q} = rabbit_amqqueue:lookup(rabbit_misc:r(V, queue, Name)), sys:suspend(amqqueue:get_pid(Q)) end || Name <- Slow],
    [Look(Topic) || Topic <- [<<"fx.slow.@a">>, <<"fx.slow.@b">>, <<"__fn_queue::fxfrozen">>]]
end),

%% A job that puts back all of a queue that stands still has the turn there, and no end.
Defined(<<"fxjobs">>, fun() -> sys:suspend(Pid(<<"fxbusy">>)), Does(<<"queue::redrive">>, <<"{\"queue\":\"__fn_queue::fxbusy\"}">>) end),
%% Three more stand still as the worker has messages of them, one of them for 21 seconds.
[When(Name, fun() -> sys:suspend(Pid(Name)) end) || Name <- [<<"fxstop">>, <<"fx.cut.@b">>]],
When(<<"fx.halt">>, fun() -> P = Pid(<<"fx.halt">>), sys:suspend(P), timer:sleep(21000), sys:resume(P) end),

%% Others at the same queue: one deletes it, one empties it, one adds to it.
%% More than 16 at once are out only as all of them go back in their order.
spawn(fun() -> Until(fun() -> Out(<<"fxlong">>) > 16 end), Delete(<<"fxlong">>) end),
When(<<"fxshrink">>, fun() -> amqp_channel:call(Ch, {'queue.purge', 0, Dlq(<<"fxshrink">>), false}) end),
After(<<"fxshrink">>, fun() -> [begin Publish(Dlq(<<"fxrain">>), <<"fx-rain">>, <<"1">>), timer:sleep(2 + N rem 3) end || N <- lists:seq(1, 2000)] end),
ok.
